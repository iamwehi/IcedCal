//! CalDAV (RFC 4791) client with RFC 6578 sync and RFC 6764 discovery.

mod client;
pub mod xml;

pub use client::{
    Account, AppliedEdit, CalDavClient, Calendar, CalendarPatch, Credentials, Error, NewCalendar,
    RemoteObject, Result, SyncChanges, SyncReport, SyncState,
};
