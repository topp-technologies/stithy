//! Who has a Stithy page in front of them: their browser says so over the
//! event socket. Emails wait while someone is looking anyway.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use stithy_core::UserId;

#[derive(Clone, Default)]
pub struct Presence {
    /// Visible pages per person.
    visible: Arc<Mutex<HashMap<UserId, u32>>>,
}

impl Presence {
    pub fn new() -> Self {
        Self::default()
    }

    /// Whether any of the person's pages is visible.
    pub fn is_present(&self, user: UserId) -> bool {
        self.visible.lock().expect("lock").get(&user).is_some_and(|n| *n > 0)
    }

    /// A page of the person's, hidden until it says otherwise; dropping it
    /// (the socket closed) counts it out.
    pub fn page(&self, user: UserId) -> Page {
        Page {
            presence: self.clone(),
            user,
            visible: false,
        }
    }

    fn count(&self, user: UserId, up: bool) {
        let mut visible = self.visible.lock().expect("lock");
        let n = visible.entry(user).or_default();
        *n = if up { *n + 1 } else { n.saturating_sub(1) };
        if *n == 0 {
            visible.remove(&user);
        }
    }
}

/// One open page.
pub struct Page {
    presence: Presence,
    user: UserId,
    visible: bool,
}

impl Page {
    pub fn set_visible(&mut self, visible: bool) {
        if visible != self.visible {
            self.visible = visible;
            self.presence.count(self.user, visible);
        }
    }
}

impl Drop for Page {
    fn drop(&mut self) {
        self.set_visible(false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn present_while_a_page_is_visible() {
        let presence = Presence::new();
        let ada = UserId::new();
        let mut a = presence.page(ada);
        let mut b = presence.page(ada);
        assert!(!presence.is_present(ada));
        a.set_visible(true);
        a.set_visible(true);
        b.set_visible(true);
        a.set_visible(false);
        assert!(presence.is_present(ada), "b is still visible");
        drop(b);
        assert!(!presence.is_present(ada));
        a.set_visible(true);
        drop(a);
        assert!(!presence.is_present(ada));
    }
}
