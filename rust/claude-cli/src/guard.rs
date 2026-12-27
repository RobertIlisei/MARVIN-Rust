//! Cleanup for a callback that is cancelled.

/// Runs `cleanup` when dropped, unless [`disarm`](Self::disarm)ed first.
///
/// The program may give up on a permission question or a hook (a cancel
/// request, a hook timeout, the end of the run). The callback's future is then
/// dropped where it waits: no code after that `await` runs. Hold one of these
/// across the wait to take down what was put up, such as a card on screen.
///
/// The cleanup is synchronous; spawn from it if it has to await.
///
/// ```no_run
/// # use marvin_claude::{CancelGuard, PermissionResult, can_use_tool};
/// # async fn ask_the_user() -> PermissionResult { unimplemented!() }
/// # fn remove_card() {}
/// let gate = can_use_tool(|_request| async {
///     let card = CancelGuard::new(remove_card);
///     let answer = ask_the_user().await;
///     card.disarm(); // answered: the card is gone already
///     Ok(answer)
/// });
/// ```
#[must_use = "a guard that is not held cleans up at once"]
pub struct CancelGuard<F: FnOnce()>(Option<F>);

impl<F: FnOnce()> CancelGuard<F> {
    pub fn new(cleanup: F) -> Self {
        Self(Some(cleanup))
    }

    /// The wait is over: nothing to clean up.
    pub fn disarm(mut self) {
        self.0 = None;
    }
}

impl<F: FnOnce()> Drop for CancelGuard<F> {
    fn drop(&mut self) {
        if let Some(cleanup) = self.0.take() {
            cleanup();
        }
    }
}
