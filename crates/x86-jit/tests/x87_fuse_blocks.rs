//! As x87_fuse.rs, without regions (`RS3_REGIONS=0`): the jcc falls through inside its block.
const REGIONS: &str = "0";
include!("x87_fuse_cases.inc");
