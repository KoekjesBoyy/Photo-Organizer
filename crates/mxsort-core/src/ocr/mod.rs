//! Offline number reading on the CPU: motorbike finder (YOLOX), text finder (DB), text reader
//! (CTC) and plate check, run with ONNX Runtime.

pub mod bikes;
pub mod det;
pub mod geom;
pub mod imgops;
pub mod plates;
pub mod pyramid;
pub mod reader;
pub mod rec;
mod session;

pub use geom::Quad;
pub use imgops::{apply_exif_orientation, decode_photo, load_photo};
pub use pyramid::Pyramid;
pub use reader::{Spent, LOOKS, Crop, PlateReader, Reading, Rider, Spot, MODELS};
pub use rec::Read;
