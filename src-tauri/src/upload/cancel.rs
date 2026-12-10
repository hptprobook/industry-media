//! Orders the user cancelled. Neither the manual queue nor automatic sends them again until the
//! user uploads that order by hand or restarts the app.
use std::collections::BTreeSet;
use std::sync::Mutex;

static CANCELLED: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());

pub const REASON: &str = "Đã huỷ theo yêu cầu";

pub fn request(pw_order_id: &str) {
    CANCELLED.lock().unwrap().insert(pw_order_id.into());
}

pub fn clear(pw_order_id: &str) {
    CANCELLED.lock().unwrap().remove(pw_order_id);
}

pub fn requested(pw_order_id: &str) -> bool {
    CANCELLED.lock().unwrap().contains(pw_order_id)
}
