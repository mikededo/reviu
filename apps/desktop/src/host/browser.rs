//! The only way out to the user's browser. A test build records the address instead.

#[cfg(not(test))]
#[allow(clippy::disallowed_methods)]
pub(super) async fn open(url: String) {
    let _ = zgx_desktop::open_url(url).await;
}

#[cfg(test)]
thread_local! {
    static OPENED: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
}

#[cfg(test)]
pub(super) async fn open(url: String) {
    OPENED.with_borrow_mut(|opened| opened.push(url));
}

#[cfg(test)]
pub(super) fn take_opened() -> Vec<String> {
    OPENED.take()
}
