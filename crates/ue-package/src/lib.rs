//! Reader for Unreal Engine 2 packages (`.u`, `.rsm`, `.utx`, `.usx`, `.ukx`, `.uax`)
//! as shipped with Rainbow Six 3: Raven Shield 1.60.

pub mod error;
pub mod font;
pub mod package;
pub mod props;
pub mod reader;
pub mod summary;
pub mod tables;
#[cfg(any(test, feature = "testing"))]
pub mod testing;
pub mod texture;

pub use error::{PackageError, Result};
pub use font::{Font, read_font};
pub use package::Package;
pub use props::{
    LeadingBlock, PropertyKind, PropertyTag, RF_HAS_STACK, StateFrame, read_leading_block,
};
pub use reader::Reader;
pub use summary::{Generation, MAGIC, PackageSummary};
pub use tables::{ExportEntry, ImportEntry, NameEntry, ObjRef};
pub use texture::{Rgba, read_texture, read_tga};
