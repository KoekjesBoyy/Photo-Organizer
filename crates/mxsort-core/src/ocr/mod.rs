//! Offline number reading on the CPU: motorbike finder (YOLOX), text finder (DB) and text
//! reader (CTC), run with ONNX Runtime.

pub mod bikes;
pub mod det;
pub mod geom;
pub mod imgops;
pub mod pyramid;
pub mod reader;
pub mod rec;
mod session;

pub use geom::Quad;
pub use imgops::{apply_exif_orientation, decode_photo, load_photo};
pub use pyramid::Pyramid;
pub use reader::{Spent, LOOKS, Crop, PlateReader, Reading, Rider, Spot, BIKE_MODEL, DET_MODEL, REC_MODEL};
pub use rec::Read;
