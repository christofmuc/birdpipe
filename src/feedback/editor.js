// Included only in the loopback review page. Model results stay immutable.
window.editor=(()=>{
 const saved=JSON.parse($("historyData").textContent), reviews=new Map(Object.entries(saved.photos));
 let revision=saved.revision, saving=false, failed=false, drawing=false, start=null, rectangle=null;
 const undoStack=[], queue=[], article=document.querySelector("article");
 const taxon=s=>({id:s.id||null,common:s.common||"",scientific:s.scientific||""});
 const same=(a,b)=>a&&b&&(a.id&&b.id?a.id===b.id:label(a).toLowerCase()===label(b).toLowerCase());
 const empty=()=>({status:"draft",notes:"",regions:{}});
 const blank=()=>({status:"undecided",accepted:null,rejected:[],confidence:"certain"});
 const current=()=>reviews.get(p.photo_id)||empty();
 const keyOf=()=>String(selected?.id??"frame");
 const choice=()=>current().regions[keyOf()]||blank();
 const excluded=v=>v?.status==="non_bird"||v?.status==="muted";
 const scope=k=>k==="frame"?"Whole frame":k.startsWith("m")?"Manual "+k.slice(1):"Region "+k;
 const decision=v=>v.accepted?label(v.accepted):v.status==="non_bird"?"Non-bird":v.status==="muted"?"Muted":v.rejected.length?"ID rejected":v.status==="bird"?"Bird, ID pending":"Undecided";
 const accepted=r=>Object.entries(r?.regions||{}).filter(([,v])=>v.accepted);
 const subject=(x,k)=>k==="frame"?x:x.regions.find(a=>String(a.id)===k);
 const corrected=x=>accepted(reviews.get(x.photo_id)).some(([k,v])=>!same(v.accepted,subject(x,k)?.suggestion));
 const status=x=>reviews.get(x.photo_id)?.status||"unreviewed";
 const titles={unreviewed:"Unreviewed",draft:"In progress",confirmed:"Finished",skipped:"Skipped",unresolved:"Unresolved",no_bird:"No birds"};
 const controls=(...items)=>{const div=node("div",null,"controls");div.append(...items);return div};
 const action=(title,fn,on)=>{const b=btn(title,fn);b.setAttribute("aria-pressed",!!on);return b};
 const heading=node("div",null,"line"), save=node("span",revision?"Saved":"Ready","save");
 save.setAttribute("role","status");
 const downloads=node("details",null,"downloads"),menu=node("div");
 downloads.append(node("summary","Export ↓"),menu);
 const links=[];
 for(const [file,title] of [["observations.json","Observations JSON"],["observations.csv","Observations CSV"],["feedback.json","Review feedback"],["results.json","Model results"]]){
  const a=node("a",title);a.href=file;a.download=file;menu.append(a);links.push(a)
 }
 const undoButton=btn("Undo",undo);
 const header=document.querySelector("header .controls");
 header.querySelector("a").remove();
 const stop=btn("End review",async()=>{
  if(queue.length||!confirm("End this local review session for all tabs? You can resume with birdpipe review."))return;
  try{
   const res=await fetch("stop",{method:"POST",headers:{"Content-Type":"application/json"}});
   if(!res.ok)throw Error();
   document.onkeydown=null;
   p=null; // Ignore resize callbacks after removing the photo stage.
   document.body.replaceChildren(node("p","Review ended. You can close this tab and resume later with birdpipe review.","notice"))
  }catch{warn("Could not reach the server. Check the terminal.")}
 });
 header.append(save,undoButton,downloads,stop);
 const banner=node("div",null,"notice");banner.hidden=true;
 document.body.prepend(banner);
 const warn=msg=>{banner.textContent=msg;banner.hidden=!msg};
 const panel=node("div",null,"edit"),summary=node("div",null,"confirm");
 const draw=btn("＋ Draw region",toggleDraw);
 $("zoom").after(draw);
 $("strip").after(summary);
 // Keep model-only information inspectable without mixing it with the review.
 const original=node("details",null,"original"), model=node("details",null,"model");
 original.append(node("summary","Original photo verdict"));
 model.append(node("summary","Model evidence"));
 const evidenceStart=$("surprises").nextElementSibling;
 original.append($("verdict"),$("surprises"));
 for(let item=evidenceStart;item;){
  const next=item.nextElementSibling;model.append(item);item=next
 }
 article.append(panel,original,model);
 const hint=document.querySelector("section > p.muted");
 hint.textContent="Enter · finish and advance    /    1–5 · accept a candidate    /    M · mute    /    X · reject    /    D · draw    /    Ctrl+Z · undo";
 filters.splice(1,0, ...["unreviewed","draft","confirmed","unresolved","skipped","no_bird"].map(k=>["human_"+k,titles[k],x=>status(x)===k]),["corrected","Corrected",corrected],["manual","Manual regions",x=>Object.values(reviews.get(x.photo_id)?.regions||{}).some(r=>r.manual_box)]);
 const bulk=btn("Review clear IDs…",previewBulk,"bulk");
 $("filter").after(bulk);
 const dialog=node("dialog");document.body.append(dialog);
 function setSaving(){
  save.textContent=failed?"Save failed":queue.length?"Saving…":revision?"Saved":"Ready";
  save.classList.toggle("error",failed);
  for(const a of links.slice(0,3))a.hidden=!revision||!!queue.length;
  stop.disabled=!!queue.length;
  undoButton.disabled=!undoStack.length||failed
 }
 async function flush(){
  if(saving||failed)return;
  saving=true;
  try{
   while(queue.length){
    const res=await fetch("feedback",{method:"POST",headers:{"Content-Type":"application/json"},body:JSON.stringify({revision,changes:queue[0]})});
    if(!res.ok)throw Error(await res.text());
    revision=await res.json();queue.shift();setSaving()
   }
  }catch(e){
   failed=true;setSaving();warn("Changes pending. "+e.message+" ");
   banner.append(btn("Retry",()=>{failed=false;warn("");flush()}),btn("Save pending edits",()=>{
    const a=node("a");a.href=URL.createObjectURL(new Blob([JSON.stringify({report_sha256:saved.report_sha256,revision,pending:queue})],{type:"application/json"}));a.download="pending-feedback.json";a.click();setTimeout(()=>URL.revokeObjectURL(a.href),1000)
   }))
  }finally{saving=false}
 }
 window.addEventListener("beforeunload",e=>{if(queue.length){e.preventDefault();e.returnValue=""}});
 function badges(entries){
  const changed=new Set(entries.map(([id])=>id));
  list.forEach((x,i)=>{
   if(!changed.has(x.photo_id))return;
   const title=$("rail").children[i].querySelector("span");
   for(const b of title.querySelectorAll(".reviewBadge"))b.remove();
   badge(x,title)
  });
  const old=$("filter").value;
  refreshFilters();
  $("filter").value=[...$("filter").options].some(o=>o.value===old)?old:"all";
 }
 function change(entries,remember=true){
  if(failed)return false;
  const previous=[];
  for(const [id,value] of entries){
   previous.push([id,reviews.get(id)||null]);
   if(value)reviews.set(id,value);else reviews.delete(id)
  }
  if(remember){undoStack.push({previous,photo:p,region:keyOf()});if(undoStack.length>100)undoStack.shift()}
  queue.push(Object.fromEntries(entries));setSaving();flush();badges(entries);warn("");return true
 }
 function undo(){
  if(failed||!undoStack.length)return;
  const u=undoStack.pop();change(u.previous,false);$("filter").value="all";filter();show(u.photo);focusRegion(u.region)
 }
 function badge(x,title){
  const review=reviews.get(x.photo_id);
  title.classList.toggle("reviewed",!!review);
  if(!review)return;
  for(const [k,v] of accepted(review)){
   title.append(node("small",scope(k)+" \u00b7 "+label(v.accepted),"reviewBadge"))
  }
  title.append(node("small",titles[status(x)]+(corrected(x)?" \u00b7 corrected":""),"reviewBadge"))
 }
 function initial(){
  const k=accepted(current())[0]?.[0];
  if(k)return k;
  const primary=p.verdict?.primary_region??(regional?p.regions[0]?.id:null);
  return primary!=null&&!excluded(current().regions[primary])?String(primary):"frame"
 }
 function manuals(){
  return Object.entries(current().regions).filter(([,v])=>v.manual_box).map(([id,v])=>{
   const box=v.manual_box.map((n,i)=>n*(i%2?p.height:p.width));
   return {id,manual:true,box,crop:box}
  })
 }
 function focusRegion(k){
  select(subject(p,k)===p?null:subject(p,k)||manuals().find(x=>x.id===k)||null)
 }
 function edit(fn,k=keyOf()){
  const data=structuredClone(current());data.status="draft";
  const v=data.regions[k]??=blank();
  fn(v,data);
  if(!change([[p.photo_id,data]]))return;
  // A decision on the current subject changes only its controls and badges.
  // Leave the large photo, overlays and evidence images mounted.
  if(k!==keyOf()||!data.regions[k]){focusRegion(k);return}
  const b=$("strip").querySelector('[data-subject="'+k+'"]');
  const box=$("boxes").querySelector('[data-subject="'+k+'"]');
  if(b)decorate(selected,box,b);
  render(true);
  if(!selected?.manual)ranking();
 }
 function accept(s){
  if(!s||s.rank==="genus"||excluded(choice()))return;
  edit(v=>{v.status="bird";v.accepted=taxon(s);v.rejected=v.rejected.filter(t=>!same(t,s))})
 }
 function reject(s){
  if(!s||s.rank==="genus"||excluded(choice()))return;
  edit(v=>{
   if(same(v.accepted,s))v.accepted=null;
   if(v.rejected.some(t=>same(t,s)))v.rejected=v.rejected.filter(t=>!same(t,s));else v.rejected.push(taxon(s))
  })
 }
 function mark(status){
  edit(v=>{v.status=v.status===status?"undecided":status;if(v.status!=="bird")v.accepted=null})
 }
 function proposed(x){
  const v=x.verdict;
  if(!v)return [];
  if(!v.regions.length)return v.primary?.rank==="species"?[["frame",v.primary]]:[];
  // Region suggestions can omit rank. Only use species from the verdict.
  return v.regions.map(id=>{
   const k=String(id),lead=subject(x,k)?.suggestion;
   return [k,v.taxa.find(s=>s.rank==="species"&&s.id===lead?.id)]
  }).filter(([,s])=>s)
 }
 function proposal(x){
  const data=empty();
  for(const [id,s] of proposed(x))data.regions[id]={...blank(),status:"bird",accepted:taxon(s)};
  data.status="confirmed";return data
 }
 function finish(state){
  const next=list[list.indexOf(p)+1],oldFilter=$("filter").value;
  let data=structuredClone(current());
  if(state==="confirmed"&&!accepted(data).length){
   if(Object.keys(data.regions).length||!proposed(p).length||["no_bird","unresolved","skipped"].includes(data.status)){warn("Choose a species or mark this photo unresolved.");return}
   data={...proposal(p),notes:data.notes}
  }
  if(state==="no_bird"){
   if(accepted(data).length&&!confirm("Clear accepted species and mark the photo as having no birds?"))return;
   for(const v of Object.values(data.regions)){v.accepted=null;if(v.status==="bird")v.status="undecided"}
  }
  data.status=state;
  if(!change([[p.photo_id,data]]))return;
  if(oldFilter.startsWith("human_")||["manual","corrected"].includes(oldFilter))filter();
  if(next&&list.includes(next))show(next);else if(list.includes(p))show(p);
  if(oldFilter!==$("filter").value)warn("Queue complete. Showing all photos.")
 }
 function previewBulk(){
  const eligible=list.filter(x=>status(x)==="unreviewed"&&x.needs_review===false&&!x.surprises?.length&&x.verdict?.regions.length<=1&&proposed(x).length===1);
  dialog.replaceChildren(node("h2","Confirm clear IDs"),node("p",eligible.length+" unreviewed photos in this list with one clear subject and no surprise flags. Existing decisions are preserved."));
  const lines=node("ol");
  for(const x of eligible)lines.append(node("li",name(x)+" · "+label(proposed(x)[0][1])));
  const apply=btn("Confirm "+eligible.length,()=>{
   change(eligible.map(x=>[x.photo_id,proposal(x)]));dialog.close();filter()
  },"primary");
  apply.disabled=!eligible.length;dialog.append(lines,controls(btn("Cancel",()=>dialog.close()),apply));dialog.showModal()
 }
 const species=new Map();
 function add(s){if(s?.id&&s.rank!=="genus"&&s.scientific)species.set(s.id,taxon(s))}
 JSON.parse($("taxa").textContent).forEach(add);
 for(const x of photos){x.suggestions.forEach(add);for(const r of x.regions){r.original?.forEach(add);r.fused?.forEach(add)}}
 const catalog=Array.from(species.values(),s=>[s,(s.common+" "+s.scientific+" "+(german[s.scientific]||"")).toLowerCase()]);
 function search(){
  const input=node("input"),results=node("div",null,"matches");
  input.type="search";input.placeholder="Search common or scientific name";input.setAttribute("aria-label","Search species");
  input.oninput=()=>{
   results.replaceChildren();const text=input.value.trim(),q=text.toLowerCase();if(!q)return;
   for(const [s] of catalog.filter(([,a])=>a.includes(q)).slice(0,8)){
    const b=btn(label(s),()=>accept(s));b.append(speciesLine(s,false));results.append(b)
   }
   if(text.length<200)results.append(btn("Use custom name “"+text+"”",()=>accept({common:text})))
  };
  input.onkeydown=e=>{if(e.key==="Enter"){e.preventDefault();results.firstChild?.click()}};
  panel.append(input,results)
 }
 function render(updating=false){
  const v=choice(),data=current(),k=keyOf(),manual=selected?.manual;
  article.classList.toggle("manualOnly",!!manual);
  $("strip").hidden=!p.regions.length&&!manuals().length;
  if(!updating)article.scrollTop=0;
  panel.replaceChildren();summary.replaceChildren();
  original.open=!!alternatives.length||!!report.source_report_sha256||!reviews.has(p.photo_id);
  if(alternatives.length||report.source_report_sha256)original.querySelector("summary").textContent="Photo verdict · "+active.name;
  original.hidden=!p.verdict&&!p.surprises?.length;
  model.open=!excluded(v)&&!manual&&data.status!=="no_bird";
  model.querySelector("summary").textContent="Model evidence for "+scope(k).toLowerCase();
  article.classList.toggle("decided",!!v.accepted||!!v.rejected.length||excluded(v));
  article.classList.toggle("excluded",excluded(v));
  heading.replaceChildren(node("div",scope(k)+" \u00b7 "+(v.accepted?"Accepted":decision(v)),"kicker"));
  if(manual)heading.append(btn("Delete box",()=>{edit((_,a)=>delete a.regions[k])}));
  panel.append(heading);
  const buttons=controls(action("Bird",()=>mark("bird"),v.status==="bird"),action("Mute",()=>mark("muted"),v.status==="muted"),action("Non-bird",()=>mark("non_bird"),v.status==="non_bird"));
  panel.append(buttons);
  if(manual)panel.append(node("small","Drawn by you. Choose a species below or leave it unresolved."));
  const lead=manual?null:(selected||p).suggestion;
  if(excluded(v)){
   panel.append(node("small","Excluded from observations. Choose Bird to identify this subject again."))
  }else if(v.accepted){
   const confidence=node("select");confidence.setAttribute("aria-label","Identification confidence");
   for(const c of ["certain","probable","uncertain"])confidence.add(new Option(human(c),c));
   confidence.value=v.confidence;confidence.onchange=()=>edit(r=>r.confidence=confidence.value);
   panel.append(node("strong","✓ "+label(v.accepted)),speciesLine(v.accepted),controls(confidence,btn("Clear",()=>edit(r=>r.accepted=null))))
  }else if(lead?.id&&lead.rank!=="genus"&&!v.rejected.some(t=>same(t,lead))){
   panel.append(speciesLine(lead),controls(btn("Accept "+label(lead),()=>accept(lead),"primary"),btn("Reject",()=>reject(lead))))
  }
  if(!excluded(v))for(const s of v.rejected)panel.append(btn("Rejected · "+label(s)+" ×",()=>reject(s),"rejected"));
  if(!excluded(v))search();
  const top=node("div",null,"line");
  top.append(node("div","Observations · "+titles[status(p)],"kicker"));
  const note=btn(data.notes?"Edit notes":"Add notes",()=>{
   const value=prompt("Review notes",current().notes);
   if(value?.length>2048){warn("Notes are limited to 2048 characters.");return}
   if(value!==null){const r=structuredClone(current());r.notes=value;change([[p.photo_id,r]]);render()}
  });
  top.append(note);summary.append(top);
  const entries=accepted(data),pills=controls();
  summary.append(node("small","Accepted species are exported automatically. You can keep reviewing this photo."));
  for(const [id,r] of Object.entries(data.regions)){
   const b=btn(scope(id)+" \u00b7 "+decision(r),()=>focusRegion(id),r.accepted?"pill":"reviewState");
   b.dataset.subject=id;
   b.setAttribute("aria-current",String(id===k));
   pills.append(b)
  }
  const canPropose=!Object.keys(data.regions).length && !["no_bird","unresolved","skipped"].includes(data.status);
  if(!pills.children.length)pills.append(node("small",canPropose&&proposed(p).length?"Proposed: "+[...new Set(proposed(p).map(([,s])=>label(s)))].join(" / "):"Choose a species or leave unresolved"));
  const confirmButton=btn(entries.length?"Finish photo & next":"Accept verdict & next",()=>finish("confirmed"),"primary");
  confirmButton.disabled=!entries.length&&(!canPropose||!proposed(p).length);
  summary.append(pills,controls(confirmButton,btn("Unresolved",()=>finish("unresolved")),btn("No birds",()=>finish("no_bird")),btn("Skip",()=>finish("skipped"))));
 }
 function decorate(x,box,b){
  const k=String(x?.id??"frame"),v=current().regions[k];
  b.dataset.subject=k;
  b.dataset.base??=b.textContent;
  b.textContent=b.dataset.base;
  if(box){box.dataset.subject=k;box.classList.toggle("dim",excluded(v))}
  if(!v)return;
  const text=scope(k)+" \u00b7 "+decision(v);
  b.title=text;
  if(box)box.setAttribute("aria-label",text);
  if(x?.manual)box.classList.add("hand");
  if(v?.status==="muted"||v?.status==="non_bird"){b.textContent+=" · "+decision(v)}
  if(v.accepted)b.textContent+=" ✓";
  else if(!excluded(v)&&v.rejected.length)b.textContent+=" · ID rejected"
 }
 function candidate(div,s,i){
  const v=choice();
  if(excluded(v))return;
  if(v.rejected.some(t=>same(t,s)))div.classList.add("rejectedChoice");
  div.append(controls(action("Accept "+(i+1),()=>accept(s),same(s,v.accepted)),action("Reject",()=>reject(s),v.rejected.some(t=>same(t,s)))))
 }
 function cancelDraw(){
  drawing=false;start=null;rectangle?.remove();rectangle=null;
  $("photo").classList.remove("drawing");draw.textContent="＋ Draw region";draw.setAttribute("aria-pressed","false")
 }
 function toggleDraw(){
  if(drawing){cancelDraw();return}
  zoom=false;boxes=true;layout();drawing=true;$("photo").classList.add("drawing");
  draw.textContent="Drag over bird · Esc to cancel";draw.setAttribute("aria-pressed","true")
 }
 function point(e){
  const rect=$("photo").getBoundingClientRect(),clamp=v=>Math.max(0,Math.min(1,v));
  return [clamp((e.clientX-rect.left)/rect.width),clamp((e.clientY-rect.top)/rect.height)]
 }
 function bounds(e){const [x,y]=point(e),[a,b]=start;return [Math.min(x,a),Math.min(y,b),Math.max(x,a),Math.max(y,b)]}
 $("photo").onpointerdown=e=>{
  if(!drawing||e.button!==0||start)return;
  e.preventDefault();$("photo").setPointerCapture(e.pointerId);start=point(e);rectangle=node("div",null,"sketch");$("photo").append(rectangle)
 };
 $("photo").onpointermove=e=>{
  if(!start)return;
  const [l,t,r,b]=bounds(e);Object.assign(rectangle.style,{left:pct(l),top:pct(t),width:pct(r-l),height:pct(b-t)})
 };
 $("photo").onpointercancel=cancelDraw;
 $("photo").onpointerup=e=>{
  if(!start)return;
  const box=bounds(e),[l,t,r,b]=box;cancelDraw();
  if((r-l)*p.width<3||(b-t)*p.height<3){warn("Draw a larger region.");return}
  const k="m"+(1+Math.max(0,...manuals().map(m=>Number(m.id.slice(1)))));
  edit(v=>{v.manual_box=box;v.status="bird"},k);panel.querySelector("input").focus()
 };
 function key(e){
  if(dialog.open||e.target.matches("input,textarea,select")||e.altKey||e.repeat)return true;
  const k=e.key.toLowerCase();
  if(e.ctrlKey||e.metaKey){if(k==="z"){e.preventDefault();undo()}return true}
  if(k==="escape"){cancelDraw();if(!failed)warn("");return true}
  if(k==="d"){toggleDraw();return true}
  if(drawing)return true;
  if(k==="enter"){
   if(e.target.matches("button:focus-visible,a,summary"))return true;
   e.preventDefault();finish("confirmed");return true
  }
  if(k==="m")mark("muted");
  else if(k==="x")reject(choice().accepted||(!selected?.manual&&(selected||p).suggestion));
  else if(k==="n")finish("no_bird");
  else if(k==="u")finish("unresolved");
  else if(k==="s")finish("skipped");
  else if(/^[1-5]$/.test(k)&&!selected?.manual)$("rank").children[Number(k)-1]?.querySelector("button")?.click();
  else return false;
  e.preventDefault();return true
 }
 setSaving();
 return {manuals,render,decorate,candidate,badge,key,cancelDraw,initial,focusRegion,resume(){
  if(revision&&!location.hash)show(photos.find(x=>status(x)==="draft")||photos.find(x=>status(x)==="unreviewed")||photos[0])
 }}
})();
