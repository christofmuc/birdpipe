# Hosting Birdpipe assets on Hugging Face

The [Hub terms](https://huggingface.co/terms-of-service#-your-content) require the uploader to have the rights to publish the files. Public repositories allow downstream use and redistribution, subject to applicable license notices. Follow the [content policy](https://huggingface.co/content-policy) and record the terms for each artifact separately. Birdpipe's MIT license covers its code.

| Files | Recommendation |
| --- | --- |
| BioCLIP ONNX encoder | Keep using the [existing pinned export](https://huggingface.co/christofmuc/bioclip-2.5-vith14-onnx/tree/5280f05d0c7f5d048a9fe8a20cd3546efb1c9624). Preserve the [upstream MIT notice](https://huggingface.co/imageomics/bioclip-2.5-vith14) with distributions. |
| Mask R-CNN and Faster R-CNN ONNX graphs | Keep local until the checkpoint redistribution terms are confirmed. |
| Bird and non-bird text vectors | Good candidates for public hosting when regenerated from pinned text inputs. Document the generation process, origins and licenses. |
| Bundle metadata with scientific and common names | Check the scope of the compilation waiver for the extracted names before publishing the combined bundles. |

## Detectors

[The exporter](tools/export_detector.py) retains learned parameters from torchvision's COCO V1 [Mask R-CNN ResNet-50 FPN V2](https://docs.pytorch.org/vision/stable/models/generated/torchvision.models.detection.maskrcnn_resnet50_fpn_v2.html) and [Faster R-CNN ResNet-50 FPN V2](https://docs.pytorch.org/vision/stable/models/generated/torchvision.models.detection.fasterrcnn_resnet50_fpn_v2.html). Converting them to ONNX leaves the rights question unchanged.

The [torchvision code license](https://github.com/pytorch/vision/blob/main/LICENSE) is BSD-3-Clause. The [pretrained model notice](https://docs.pytorch.org/vision/stable/models.html) specifically warns that weights can have their own terms. I found no explicit grant covering redistribution of these two checkpoints as converted ONNX files. This is an unresolved permission question. Ask the maintainers whether the BSD terms cover redistribution of the two COCO V1 checkpoints in ONNX form, including commercial downstream use, and what notices to include. Until clarified, [export locally](DETECTION.md#prepare-detector-assets-once) or evaluate a detector with an explicit weights license.

## Text embeddings

[Birdpipe's builder](tools/prepare.py) uses the [BioCLIP 2.5 Huge text encoder](https://huggingface.co/imageomics/bioclip-2.5-vith14/tree/6e3d04e3d6522012c88181085c5ae666e14c45cd) and [TreeOfLife-200M taxonomy JSON](https://huggingface.co/datasets/imageomics/TreeOfLife-200M/tree/5f2dc493b3dc0e544438a04038ab15faa646b749/embeddings). For a public build, regenerate both vector sets without the optional precomputed text tensor. These are numerical representations of names. They contain no photos, image embeddings, field observations or user data.

The [dataset license section](https://huggingface.co/datasets/imageomics/TreeOfLife-200M#licensing-information) dedicates the compilation to the public domain under CC0 and describes separate source terms. The [embedding documentation](https://huggingface.co/datasets/imageomics/TreeOfLife-200M/blob/main/embeddings/README.md) explains how names are selected from catalog metadata. The JSON bundles retain those names and row identifiers. Confirm with Imageomics that the waiver covers reuse of this taxonomy and common-name subset, including any required source credits. If necessary, publish only regenerated vectors keyed by row and construct labels locally from the pinned upstream JSON.

For each cleared asset, publish provenance, citations, applicable notices, the build recipe and checksums. Pin its immutable Hub revision and file URL in [models.json](models.json). Verify a clean install against the published bytes before releasing a binary.
