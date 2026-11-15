//! Fetching thumbnails and feeds.

use gtk::glib;
use gtk::glib::translate::IntoGlib;
use soup::prelude::*;

thread_local! {
    static SESSION: soup::Session = soup::Session::new();
}

pub async fn get(url: &str) -> Result<glib::Bytes, String> {
    let message = soup::Message::new("GET", url).map_err(|e| format!("Bad address {url}: {e}"))?;
    let session = SESSION.with(Clone::clone);
    let body = session
        .send_and_read_future(&message, glib::Priority::DEFAULT)
        .await
        .map_err(|e| format!("Could not reach YouTube: {e}"))?;
    let status = message.status();
    if status != soup::Status::Ok {
        let reason = message.reason_phrase().unwrap_or_default();
        return Err(format!("YouTube answered {} {reason}", status.into_glib()));
    }
    Ok(body)
}
