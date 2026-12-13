//! IcedCal's backend: iCalendar data, recurrence, and CalDAV sync.

pub mod alarm;
pub mod expand;
pub mod ical;
pub mod model;
pub mod todo;

pub use alarm::{Action, Alarm, DueAlarm, Related, Trigger};
pub use expand::{Occurrence, RecurrenceError};
pub use ical::{IcalDuration, IcalTime, RecurRule};
pub use model::{CalendarObject, Item, ItemKind};
pub use todo::TodoStatus;
pub mod edit;
pub use edit::{EditError, EditOutcome, EditScope};
pub mod caldav;
