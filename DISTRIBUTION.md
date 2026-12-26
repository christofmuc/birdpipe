# Birdpipe distribution review

**Release decision for a Python-free installation.** Keep both Mask R-CNN graphs off public mirrors until the checkpoint rights are clear. Ship the conversion code separately if useful. The encoder has an explicit grant. The remaining release work includes tracing the label and vector sources and packaging notices. This review covers the tested Apple silicon configuration and public redistribution, including commercial downstream use.

The [Hub terms](https://huggingface.co/terms-of-service#-your-content) require the uploader to have the rights to publish the files. Public repositories allow downstream use and redistribution, subject to applicable license notices. Follow the [content policy](https://huggingface.co/content-policy) and record the terms for each artifact separately. Birdpipe's MIT license covers its code.

| Files | Recommendation |
| --- | --- |
| BioCLIP ONNX encoder | Keep using the [existing pinned export](https://huggingface.co/christofmuc/bioclip-2.5-vith14-onnx/tree/5280f05d0c7f5d048a9fe8a20cd3546efb1c9624). Preserve the [upstream MIT notice](https://huggingface.co/imageomics/bioclip-2.5-vith14) with distributions. |
| Mask R-CNN, its Core ML variant and Faster R-CNN | Keep local until the checkpoint redistribution terms are confirmed. |
| RF-DETR Seg Small | [Roboflow](https://roboflow.com/model-licenses/rf-detr) lists the segmentation weights under Apache 2.0. The default [third-party ONNX export](https://huggingface.co/Troylink/rfdetr-seg-onnx/tree/861cfb273b0892f60dff2464e0baa03f9d6cc182) also declares Apache 2.0. Preserve applicable notices, the license and modification history if redistributing. |
| Bird and non-bird text vectors | Good candidates for public hosting when regenerated from pinned text inputs. Document the generation process, origins and licenses. |
| Bundle metadata with scientific and common names | Check the scope of the compilation waiver for the extracted names before publishing the combined bundles. |
| ONNX Runtime 1.32.0 for Apple silicon | MIT with third-party obligations. Prefer the upstream release download. |
| Birdpipe executable | MIT for project code. Include the applicable dependency and data notices. |

## Detectors

[The exporter](tools/export_detector.py) retains learned parameters from torchvision's COCO V1 [Mask R-CNN ResNet-50 FPN V2](https://docs.pytorch.org/vision/stable/models/generated/torchvision.models.detection.maskrcnn_resnet50_fpn_v2.html) and [Faster R-CNN ResNet-50 FPN V2](https://docs.pytorch.org/vision/stable/models/generated/torchvision.models.detection.fasterrcnn_resnet50_fpn_v2.html). Converting them to ONNX leaves the rights question unchanged.

The [torchvision code license](https://github.com/pytorch/vision/blob/main/LICENSE) is BSD-3-Clause. The [pretrained model notice](https://docs.pytorch.org/vision/stable/models.html) specifically warns that weights can have their own terms. I found no explicit grant covering redistribution of these two checkpoints as converted ONNX files. This is an unresolved permission question. Ask the maintainers whether the BSD terms cover redistribution of the two COCO V1 checkpoints in ONNX form, including commercial downstream use, and what notices to include. Until clarified, [export locally](DETECTION.md#prepare-detector-assets-once) or evaluate a detector with an explicit weights license.

The installed TorchVision 0.26.0 [model definition](https://github.com/pytorch/vision/blob/v0.26.0/torchvision/models/detection/mask_rcnn.py) identifies [the checkpoint](https://download.pytorch.org/models/maskrcnn_resnet50_fpn_v2_coco-73cbd019.pth). Its SHA-256 matched the exporter pin. I found no license file inside that archive. The [Core ML conversion](tools/prepare_coreml.py) pads proposal features and slices the result. Both `mask.onnx` and `mask-coreml.onnx` retain the learned weights. Neither a different graph layout nor hosting downloads separately resolves the permission question.

Suggested question for TorchVision maintainers

> Does the BSD-3-Clause license cover the pretrained weights in `maskrcnn_resnet50_fpn_v2_coco-73cbd019.pth` and `fasterrcnn_resnet50_fpn_v2_coco-dd69338a.pth`? May we export them to ONNX, modify the graph for Core ML, and publicly redistribute the resulting weights for commercial and noncommercial use? Which notices or other conditions apply?

## Encoder

The [pinned BioCLIP card](https://huggingface.co/imageomics/bioclip-2.5-vith14/blob/6e3d04e3d6522012c88181085c5ae666e14c45cd/README.md) declares MIT. The [export license](https://huggingface.co/christofmuc/bioclip-2.5-vith14-onnx/blob/5280f05d0c7f5d048a9fe8a20cd3546efb1c9624/LICENSE) permits modification, redistribution and sale. Preserve the entire license with all contributor credits for FP32 and FP16. The current installer downloads model bytes without the notice. Include it with Birdpipe and any separate model package.

## Text embeddings

[Birdpipe's builder](tools/prepare.py) uses the [BioCLIP 2.5 Huge text encoder](https://huggingface.co/imageomics/bioclip-2.5-vith14/tree/6e3d04e3d6522012c88181085c5ae666e14c45cd) and [TreeOfLife-200M taxonomy JSON](https://huggingface.co/datasets/imageomics/TreeOfLife-200M/tree/5f2dc493b3dc0e544438a04038ab15faa646b749/embeddings). For a public build, regenerate both vector sets without the optional precomputed text tensor. These are numerical representations of names. They contain no photos, image embeddings, field observations or user data.

The [dataset license section](https://huggingface.co/datasets/imageomics/TreeOfLife-200M#licensing-information) dedicates the compilation to the public domain under CC0 and describes separate source terms. The [embedding documentation](https://huggingface.co/datasets/imageomics/TreeOfLife-200M/blob/main/embeddings/README.md) explains how names are selected from catalog metadata. The JSON bundles retain those names and row identifiers. Confirm with Imageomics that the waiver covers reuse of this taxonomy and common-name subset, including any required source credits. If necessary, publish only regenerated vectors keyed by row and construct labels locally from the pinned upstream JSON.

The [pinned dataset card](https://huggingface.co/datasets/imageomics/TreeOfLife-200M/blob/5f2dc493b3dc0e544438a04038ab15faa646b749/README.md) distinguishes the compilation from underlying text and media. It lists a noncommercial GBIF occurrence snapshot. The [GBIF Backbone Taxonomy](https://www.gbif.org/dataset/d7dddbf4-2cf0-4f39-9b2a-bb099caae36c) used for vernacular names is a separate [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/) source. Credit GBIF Secretariat, link the [source](https://doi.org/10.15468/39omei) and license, retain supplied notices and explain filtering and reformatting. Check the exact source version. The occurrence terms do not automatically apply to every generated vector.

The Mac test used selected, normalized rows from Imageomics’ published `txt_emb_bioclip-2.5-vith14.npy`. Both local vector files and both JSON manifests differed from the four release hashes. Do not upload these test files as the pinned release. I found no separate grant for those precomputed rows in the embedding documentation. Verify coverage or regenerate vectors from cleared inputs. The executable also embeds [aggregate counts](src/training_counts.json) derived from the catalog. Record their source and aggregation method with the release.

## Runtime and executable

The [Microsoft release](https://github.com/microsoft/onnxruntime/releases/tag/v1.32.0) for macOS arm64 includes `LICENSE` (MIT), `ThirdPartyNotices.txt` and `Privacy.md`. If repackaging the dylib, retain these files and check component obligations. The notices identify Eigen under [MPL 2.0, section 3.2](https://www.mozilla.org/en-US/MPL/2.0/#distribution-of-executable-form). Make the covered source available and tell recipients how to obtain it. Check the [pinned Eigen revision](https://github.com/microsoft/onnxruntime/blob/v1.32.0/cmake/deps.txt) and any build patches. A first-run download directly from Microsoft avoids maintaining our own runtime mirror.

Birdpipe's [MIT license](LICENSE) permits modification and redistribution with its notice. A locked Cargo metadata scan for `aarch64-apple-darwin` found permissive license declarations, including combined terms for AWS-LC and Unicode data. Generate notices for the actual linked release, including applicable native components and [CDLA-Permissive 2.0](https://cdla.dev/permissive-2-0/) for shared `webpki-roots` data. Metadata alone does not audit vendored code. This review excludes other platforms, optional language packs and redistribution of sample photos.

## Publication checklist

For each cleared asset, publish provenance, citations, applicable notices, the build recipe and checksums. Pin its immutable Hub revision and file URL in [models.json](models.json). Verify a clean install against the published bytes before releasing a binary.
