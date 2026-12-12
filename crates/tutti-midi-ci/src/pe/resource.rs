//! The standard Resources of Property Exchange, typed (M2-103 §8 to §14, M2-105
//! to M2-109, M2-111, M2-112, M2-117).

mod cache;
mod channels;
mod client;
mod controllers;
mod data;
mod entry;
mod fields;
mod info;
mod kind;
mod link;
mod list;
mod programs;
mod request;
mod server;
mod simple;
mod state;
mod store;

pub use cache::PeCacheScope;
pub use channels::{PeChannelEntry, PeCluster};
pub use client::{
    CallError, CallId, MAX_LIST_ENTRIES, PaginationError, ResourceAction, ResourceError,
    ResourceEvent, ResourceInitiator, UpdateKind,
};
pub use controllers::{
    CcIndex, ControllerIndexError, ControllerListError, CtrlControl, CtrlRange, PeAllCtrlEntry,
    PeChCtrlEntry, PeController, PeCtrl, PeCtrlMapEntry,
};
pub use data::{OpaqueBody, PeBinary, PeData, PeOpaque};
pub use entry::{EntryError, PeResourceList, ResourceEntry, ResourceEntryBuilder};
pub use fields::{
    ClusterKind, CtrlKind, CtrlValueKind, ExtensionError, InvalidValueError, ModeId, ParamPath,
    ParamPathError, PeBankProgram, PeChannel, PeDataError, PeDataValueError, PeExtensions,
    PeMidiMode, PeMidiModeError, PeText, Place, Priority, RoleName, SignificantBits, StepCount,
    TypeHint, UnlistedTextError,
};
pub use info::{PeDeviceInfo, PeJsonSchema};
pub use kind::{
    CanSet, CustomResource, PeResource, ResIdUse, ResourceDefaults, StandardResource,
    UnmodelledResource, UntypedResource,
};
pub use link::{
    ColumnSource, ConfirmIcon, ConfirmType, Confirmation, LinkRole, PeColumn, PeLink,
    SelectorAction, SimpleAction,
};
pub use list::EntryList;
pub use programs::{PeModeEntry, PeProgramEntry};
pub use request::{
    ActionError, RequestRefusedError, ResourceGet, ResourceSet, ResourceTarget, SetBody,
};
pub use server::{
    DEFAULT_MAX_SUBSCRIPTIONS, PublishError, ResourceResponder, ResponderAction, ResponderEvent,
    ResponderSettings,
};
#[cfg(feature = "serde")]
pub use state::SavedStateError;
pub use state::{
    Arrival, CommonState, GetStateError, PeState, PeStateEntry, RefusedAt, RestoreError,
    SavedState, StateDevice, StateDeviceError, StateId, StateRev, StateSize, StateStamp,
    StateVerdict, UnixSeconds,
};
pub use store::{ResourceStore, StoreError};

#[cfg(test)]
mod behaviour;
#[cfg(test)]
mod exchange;
#[cfg(test)]
mod tests;
