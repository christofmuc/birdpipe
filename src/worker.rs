//! Local, serialized mailbox. The client owns the submission lock until the
//! report is complete. The daemon owns the lifetime lock even during inference.
use crate::Args;
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    env,
    fs::{self, File, TryLockError},
    io::ErrorKind,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread::sleep,
    time::{Duration, Instant, SystemTime},
};

const POLL: Duration = Duration::from_millis(75);

#[derive(Serialize, Deserialize)]
struct Request {
    id: u128,
    manifest: PathBuf,
    report: PathBuf,
    occurrences: Option<PathBuf>,
}

fn lock_file(path: PathBuf) -> Result<File> {
    Ok(File::options()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(path)?)
}

fn try_acquire(file: &File) -> Result<bool> {
    match file.try_lock() {
        Ok(()) => Ok(true),
        Err(TryLockError::WouldBlock) => Ok(false),
        Err(TryLockError::Error(e)) => Err(e.into()),
    }
}

fn publish(path: &Path, data: &[u8]) -> Result<()> {
    let tmp = path.with_extension("tmp");
    fs::write(&tmp, data)?;
    fs::rename(tmp, path)?;
    Ok(())
}

fn directory(args: &Args) -> Result<PathBuf> {
    // Only the three request paths may vary within a worker. Include changes
    // to installed graphs, labels and runtime in the cache identity.
    let mut hash = Sha256::new();
    let encoder = args.models.join(if args.backend == crate::Backend::Cuda16 {
        "fp16"
    } else {
        "fp32"
    });
    let detector = if args.detector == Some(crate::detect::Kind::Mask) {
        "mask"
    } else {
        "faster"
    };
    for path in [
        env::current_exe()?,
        PathBuf::from(env::var_os("ORT_DYLIB_PATH").context("Missing ORT_DYLIB_PATH")?),
        encoder.join("encoder.onnx"),
        encoder.join("encoder.weights"),
        args.bundle.join("bundle.json"),
        args.bundle.join("vectors.f32"),
        args.bundle.join("nonbirds/bundle.json"),
        args.bundle.join("nonbirds/vectors.f32"),
        args.detector_dir.join(format!("{detector}.onnx")),
        args.detector_dir.join(format!("{detector}-cuda.onnx")),
    ] {
        hash.update(format!("{:?}", std::path::absolute(&path)?));
        if path.try_exists()? {
            let metadata = path.metadata()?;
            hash.update(format!("{:?}/{}", metadata.modified()?, metadata.len()));
        }
    }
    hash.update(format!(
        "{:?}/{:?}/{:?}/{:?}/{}/{}",
        args.backend,
        args.detector.unwrap(),
        args.threshold,
        args.recovery_threshold,
        args.tile_size,
        args.idle_seconds
    ));
    Ok(args
        .worker_dir
        .as_ref()
        .unwrap()
        .join(format!("{:x}", hash.finalize())))
}

// PowerShell and Command::output wait for EOF on their capture pipes. Even
// with redirected stdio, CreateProcess may also inherit the original handles.
#[cfg(windows)]
fn detach_pipes() -> Result<()> {
    use windows_sys::Win32::{
        Foundation::{HANDLE_FLAG_INHERIT, INVALID_HANDLE_VALUE, SetHandleInformation},
        System::Console::{GetStdHandle, STD_ERROR_HANDLE, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE},
    };
    for stream in [STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, STD_ERROR_HANDLE] {
        // SAFETY: this single-threaded client borrows its own standard handles
        // and only clears the inheritance bit. They remain open for client I/O.
        unsafe {
            let handle = GetStdHandle(stream);
            if !handle.is_null()
                && handle != INVALID_HANDLE_VALUE
                && SetHandleInformation(handle, HANDLE_FLAG_INHERIT, 0) == 0
            {
                return Err(std::io::Error::last_os_error().into());
            }
        }
    }
    Ok(())
}

pub fn dispatch(args: Args) -> Result<()> {
    let dir = directory(&args)?;
    fs::create_dir_all(&dir)?;
    let client = lock_file(dir.join("client.lock"))?;
    let lifetime = lock_file(dir.join("worker.lock"))?;
    if let Some(key) = &args.serve {
        ensure!(
            dir.ends_with(key) && key.len() == 64,
            "Model files changed during launch"
        );
        ensure!(try_acquire(&lifetime)?, "Worker already running");
        return serve(args, &dir, client, lifetime);
    }

    client.lock()?;
    let job = Request {
        id: SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)?
            .as_nanos(),
        manifest: std::path::absolute(args.manifest.unwrap())?,
        report: std::path::absolute(args.report.unwrap())?,
        occurrences: args.occurrences.map(std::path::absolute).transpose()?,
    };
    let reply = dir.join(format!("{}.reply", job.id));
    let cold = try_acquire(&lifetime)?;
    if cold {
        lifetime.unlock()?;
    }
    publish(&dir.join("request.json"), &serde_json::to_vec(&job)?)?;
    let mut child = if cold {
        let mut cmd = Command::new(env::current_exe()?);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            detach_pipes()?;
            cmd.creation_flags(0x08000000); // CREATE_NO_WINDOW
        }
        Some(
            cmd.arg("--serve")
                .arg(dir.file_name().unwrap())
                .args(env::args_os().skip(1))
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::from(File::create(dir.join("worker.log"))?))
                .spawn()?,
        )
    } else {
        None
    };
    loop {
        sleep(POLL);
        let stopped = if let Some(process) = &mut child {
            process.try_wait()?.is_some()
        } else {
            try_acquire(&lifetime)?
        };
        match fs::read_to_string(&reply) {
            Ok(error) => {
                fs::remove_file(reply)?;
                ensure!(error.is_empty(), "{error}");
                std::io::copy(
                    &mut File::open(job.report.join("results.json"))?,
                    &mut std::io::stdout(),
                )?;
                return Ok(());
            }
            Err(e) if e.kind() == ErrorKind::NotFound => (),
            Err(e) => return Err(e.into()),
        }
        if stopped {
            bail!(
                "Inference worker stopped. See {}",
                dir.join("worker.log").display()
            );
        }
    }
}

fn serve(mut args: Args, dir: &Path, client: File, lifetime: File) -> Result<()> {
    let idle = Duration::from_secs(args.idle_seconds);
    let mut last = Instant::now();
    let mut cache = None;
    let pending = dir.join("request.json");
    let active = dir.join("active.json");
    loop {
        match fs::rename(&pending, &active) {
            Ok(()) => {
                let job: Request = serde_json::from_slice(&fs::read(&active)?)?;
                fs::remove_file(&active)?;
                args.manifest = Some(job.manifest);
                args.report = Some(job.report);
                args.occurrences = job.occurrences;
                let error = crate::run(args.clone(), &mut cache)
                    .err()
                    .map(|e| format!("{e:#}"))
                    .unwrap_or_default();
                publish(&dir.join(format!("{}.reply", job.id)), error.as_bytes())?;
                last = Instant::now();
            }
            Err(e) if e.kind() == ErrorKind::NotFound => {
                // Close the lifetime lock under the submission lock so a client
                // arriving at the deadline always sees a consistent state.
                if last.elapsed() >= idle && try_acquire(&client)? {
                    drop(cache);
                    drop(lifetime);
                    return Ok(());
                }
                sleep(POLL);
            }
            Err(e) => return Err(e.into()),
        }
    }
}
