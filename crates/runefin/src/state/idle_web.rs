//! The desktop's idle inhibitor on the web: a page cannot block the machine's sleep.

#[derive(Default)]
pub struct IdleGuard;

impl IdleGuard {
    pub fn hold(&mut self) {}

    pub fn release(&mut self) {}

    pub fn active(&mut self) -> bool {
        false
    }
}
