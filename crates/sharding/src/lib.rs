//! Immutable routing table for a node epoch. The placement adapter supplies bucket IDs.
use rr_kernel::Owner;
use rr_transactions::Route;
#[derive(Debug, PartialEq, Eq)]
pub enum Dispatch {
    Inline,
    Message(Owner),
    Coordinate,
    Session,
}
pub fn dispatch(home: Owner, route: &Route) -> Dispatch {
    match route {
        Route::Local(o) if *o == home => Dispatch::Inline,
        Route::Local(o) => Dispatch::Message(*o),
        Route::Coordinated(_) | Route::Global => Dispatch::Coordinate,
        Route::NoKeys => Dispatch::Session,
    }
}

mod worker;
pub use worker::Worker;
