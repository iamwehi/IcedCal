//! IcedCal's backend: iCalendar data, recurrence, and CalDAV sync.

pub mod expand;
pub mod ical;
pub mod model;

pub use expand::{Occurrence, RecurrenceError};
pub use ical::{IcalDuration, IcalTime, RecurRule};
pub use model::{CalendarObject, Item, ItemKind};
pub mod edit;
pub use edit::{EditError, EditOutcome, EditScope};
pub mod caldav;
