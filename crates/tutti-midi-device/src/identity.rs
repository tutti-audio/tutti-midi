//! Which device is which: the table of devices the operating system reports, the identity that
//! names one across restarts, and the listing a saved device is restored against.

mod id;
mod learned;
mod table;

pub use id::{DeviceId, DeviceInfo, OsPortIdentity, PortDirection, PortHandle, WinMmPort};
pub use learned::{Learned, Match, SavedDevice};
pub use table::{BindPolicy, DeviceEvent, DeviceTable, OsChange, OsDevice, Resolved};
