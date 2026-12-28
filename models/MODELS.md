# The four networks of MX Sorter

They find the motorbikes, find the text on them, read it, and tell whether it is on a number plate
at all. They run on the processor of an ordinary computer, without internet. All four are, or are
made from, ready-made models under the Apache License 2.0 (text in
[`LICENSE-APACHE-2.0.txt`](LICENSE-APACHE-2.0.txt)). Only the last layer of `plates.onnx` was
fitted by this project.

| file | what it does | size | sha256 |
|---|---|---:|---|
| `yolox_tiny.onnx` | finds motorbikes and people | 20.2 MB | `427cc366d34e27ff7a03e2899b5e3671425c262ea2291f88bb942bc1cc70b0f7` |
| `finder.onnx` | finds where there is text on a rider | 4.7 MB | `b79ff2c52c9591d6f19745f1024f7674a535055b65c888caf45e7c86e5d57816` |
| `reader.onnx` | reads one piece of text | 12.1 MB | `3b19d0d5e2fc8c6a58b6253d6a1d3c85a77928caa8ae0d17e61e19618892b230` |
| `plates.onnx` | tells a rider's number from a glove, a helmet or a logo | 9.5 MB | `0d18232eb2df058320fa816c9efd3ddffaeab263ea4b2f64f8c468eaa49878ba` |

## Where they come from

**`yolox_tiny.onnx`** is the official file of [YOLOX](https://github.com/Megvii-BaseDetection/YOLOX)
(Megvii), unchanged:
`https://github.com/Megvii-BaseDetection/YOLOX/releases/download/0.1.1rc0/yolox_tiny.onnx`.
It was trained on COCO, which has a class for motorcycles.

**`finder.onnx`** and **`reader.onnx`** are changed versions of two
[PaddleOCR](https://github.com/PaddlePaddle/PaddleOCR) models, in the ONNX form of
[RapidOCR](https://github.com/RapidAI/RapidOCR). The originals are on the
[RapidOCR hub](https://www.modelscope.cn/models/RapidAI/RapidOCR) (tag `v3.9.2`):

| ours | original | sha256 of the original |
|---|---|---|
| `finder.onnx` | `onnx/PP-OCRv5/det/ch_PP-OCRv5_det_mobile.onnx` | `4d97c44a20d30a81aad087d6a396b08f786c4635742afc391f6621f5c6ae78ae` |
| `reader.onnx` | `onnx/PP-OCRv6/rec/PP-OCRv6_rec_small.onnx` | `6f327246b50388f3c176ae304bd95767ea6dc0c9ae92153ef8cbe210b3c14884` |

What was changed, so that they are quicker on a slow computer:

- the finder: two heavy layers are each replaced by two light ones that give nearly the same
  output on photos of riders (about 28 % faster);
- the reader: it knew 18 710 characters, nearly all of them Chinese. Only the 94 printable ASCII
  characters, the space and the "nothing here" sign are left (about 20 % faster, 9 MB smaller).

`bench/slim_models.py` makes both files again from the originals.

**`plates.onnx`** is the first half of `yolox_tiny.onnx`, which knows a lot about how motorbikes and
people look, with one small layer on top. That layer was fitted on 1062 boxes in web photos that were
judged by eye: on a rider's number or not. They are in `test-data/web/boxes.csv`, with 499 more in
the photos of `test-data/web/labels.json` that only check it. `bench/plate_check.py` makes the file
again; it needs those photos.

## Tensors

| file | input | output |
|---|---|---|
| `yolox_tiny.onnx` | `[1, 3, 416, 416]`, BGR 0–255, picture top left, rest filled with 114 | `[1, 3549, 85]`: centre, log size, sureness, 80 classes (3 = motorbike, 0 = person), per cell |
| `finder.onnx` | `[1, 3, H, W]`, BGR, mean/std of ImageNet, sides multiples of 32 | `[1, 1, H, W]`: chance of text per pixel |
| `reader.onnx` | `[N, 3, 48, W]`, BGR −1…1 | `[N, W/8, 96]`: chance per character and place; the characters are in the file (`character` in the metadata) |
| `plates.onnx` | `[3, 3, 128, 128]`, BGR 0–255: one box seen from 2, 3.5 and 6 times its size, the first two turned along with the text | `[1, 1]`: log-odds that it is on a rider's number; `[1, 1728]`: what the small layer gets, only for `bench/plate_check.py` |

The code that uses them is `crates/mxsort-core/src/ocr/`.
