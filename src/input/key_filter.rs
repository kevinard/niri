//! Sticky, slow and bounce keys, applied to the keys of physical keyboards.
//!
//! The filter decides which key presses and releases the rest of niri sees. A sticky modifier is
//! simply kept pressed: its release is withheld until the next key or click has used it. Binds and
//! clients then need no special handling.

use std::collections::{HashMap, HashSet};
use std::hash::Hash;
use std::time::Duration;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Options {
    /// A modifier pressed and released alone applies to the next key; twice in a row, it stays
    /// until pressed a third time.
    pub sticky: bool,
    /// How long a key must be held before it counts.
    pub slow: Option<Duration>,
    /// For how long after its release another press of the same key does not count.
    pub bounce: Option<Duration>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyKind {
    Modifier,
    /// Caps Lock and the like: neither sticky nor using up sticky modifiers.
    Lock,
    Other,
}

/// A key press or release for the rest of niri to process.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Change<K> {
    pub key: K,
    pub pressed: bool,
}

/// What came of a physical press.
#[derive(Debug, PartialEq, Eq)]
pub enum Press<K> {
    Changes(Vec<Change<K>>),
    /// Call [`KeyFilter::held`] with this number after the delay.
    Wait {
        delay: Duration,
        number: u64,
    },
}

#[derive(Debug)]
struct Latch<K> {
    key: K,
    locked: bool,
    /// A key press has used the modifier, so it goes with that key's release.
    used: bool,
}

#[derive(Debug)]
pub struct KeyFilter<K> {
    /// Keys that are held but do not count yet, with the number of their press.
    waiting: HashMap<K, (KeyKind, u64)>,
    next_number: u64,
    /// Held keys whose press did not count.
    ignored: HashSet<K>,
    released_at: HashMap<K, Duration>,
    /// Physically held modifiers that no other key has used.
    alone: HashSet<K>,
    /// Modifiers that are not necessarily held, but that the rest of niri sees pressed.
    latches: Vec<Latch<K>>,
}

impl<K> Default for KeyFilter<K> {
    fn default() -> Self {
        Self {
            waiting: HashMap::new(),
            next_number: 0,
            ignored: HashSet::new(),
            released_at: HashMap::new(),
            alone: HashSet::new(),
            latches: Vec::new(),
        }
    }
}

impl<K: Copy + Eq + Hash> KeyFilter<K> {
    pub fn press(&mut self, options: Options, key: K, kind: KeyKind, time: Duration) -> Press<K> {
        if let Some(delay) = options.slow {
            let number = self.next_number;
            self.next_number += 1;
            self.waiting.insert(key, (kind, number));
            return Press::Wait { delay, number };
        }
        Press::Changes(self.count_press(options, key, kind, time))
    }

    /// The slow keys delay of a press is over.
    pub fn held(
        &mut self,
        options: Options,
        key: K,
        number: u64,
        time: Duration,
    ) -> Vec<Change<K>> {
        match self.waiting.get(&key) {
            Some((kind, waiting)) if *waiting == number => {
                let kind = *kind;
                self.waiting.remove(&key);
                self.count_press(options, key, kind, time)
            }
            _ => Vec::new(),
        }
    }

    fn count_press(
        &mut self,
        options: Options,
        key: K,
        kind: KeyKind,
        time: Duration,
    ) -> Vec<Change<K>> {
        let bounced = options.bounce.is_some_and(|bounce| {
            self.released_at
                .get(&key)
                .is_some_and(|released| time.saturating_sub(*released) < bounce)
        });
        if bounced {
            self.ignored.insert(key);
            return Vec::new();
        }

        let mut changes = Vec::new();
        match kind {
            KeyKind::Modifier if options.sticky => {
                self.alone.insert(key);
                if self.latches.iter().any(|latch| latch.key == key) {
                    // It is pressed already.
                    return changes;
                }
            }
            KeyKind::Modifier | KeyKind::Lock => {}
            KeyKind::Other => {
                // The previous key may still be down when typing fast.
                self.release_used(&mut changes);
                self.use_modifiers();
            }
        }
        changes.push(Change { key, pressed: true });
        changes
    }

    pub fn release(
        &mut self,
        options: Options,
        key: K,
        kind: KeyKind,
        time: Duration,
    ) -> Vec<Change<K>> {
        if self.waiting.remove(&key).is_some() {
            return Vec::new();
        }
        if options.bounce.is_some() {
            self.released_at.insert(key, time);
        } else {
            self.released_at.clear();
        }
        if self.ignored.remove(&key) {
            return Vec::new();
        }

        let alone = self.alone.remove(&key);
        let latch = self.latches.iter().position(|latch| latch.key == key);
        if alone && options.sticky {
            match latch {
                None => {
                    self.latches.push(Latch {
                        key,
                        locked: false,
                        used: false,
                    });
                    return Vec::new();
                }
                Some(index) if !self.latches[index].locked => {
                    self.latches[index].locked = true;
                    return Vec::new();
                }
                Some(_) => {}
            }
        }
        if let Some(index) = latch {
            self.latches.remove(index);
        }

        let mut changes = vec![Change {
            key,
            pressed: false,
        }];
        if kind == KeyKind::Other {
            self.release_used(&mut changes);
        }
        changes
    }

    /// A pointer button was pressed: it uses the sticky modifiers like a key.
    pub fn use_modifiers(&mut self) {
        self.alone.clear();
        for latch in &mut self.latches {
            latch.used = true;
        }
    }

    /// The modifiers to release after a pointer button was released.
    pub fn used_modifiers(&mut self) -> Vec<Change<K>> {
        let mut changes = Vec::new();
        self.release_used(&mut changes);
        changes
    }

    /// Releases every sticky modifier, for when sticky keys are turned off.
    pub fn clear_sticky(&mut self) -> Vec<Change<K>> {
        self.alone.clear();
        self.latches
            .drain(..)
            .map(|latch| Change {
                key: latch.key,
                pressed: false,
            })
            .collect()
    }

    /// Forgets the keys of a keyboard that is gone, as their releases will not arrive.
    pub fn forget(&mut self, gone: impl Fn(&K) -> bool) {
        self.waiting.retain(|key, _| !gone(key));
        self.ignored.retain(|key| !gone(key));
        self.released_at.retain(|key, _| !gone(key));
        self.alone.retain(|key| !gone(key));
        self.latches.retain(|latch| !gone(&latch.key));
    }

    fn release_used(&mut self, changes: &mut Vec<Change<K>>) {
        self.latches.retain(|latch| {
            let keep = latch.locked || !latch.used;
            if !keep {
                changes.push(Change {
                    key: latch.key,
                    pressed: false,
                });
            }
            keep
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: char = 'a';

    fn millis(millis: u64) -> Duration {
        Duration::from_millis(millis)
    }

    #[test]
    fn slow_keys_count_once_held() {
        let options = Options {
            slow: Some(millis(300)),
            ..Options::default()
        };
        let mut filter = KeyFilter::default();
        let press = |filter: &mut KeyFilter<char>| match filter.press(
            options,
            KEY,
            KeyKind::Other,
            millis(0),
        ) {
            Press::Wait { number, .. } => number,
            press => panic!("{press:?}"),
        };

        // A brush against the key, then a real press: only the latter's own delay counts.
        let brushed = press(&mut filter);
        assert_eq!(
            filter.release(options, KEY, KeyKind::Other, millis(100)),
            []
        );
        let meant = press(&mut filter);
        assert_eq!(filter.held(options, KEY, brushed, millis(300)), []);
        let change = |pressed| Change { key: KEY, pressed };
        assert_eq!(
            filter.held(options, KEY, meant, millis(400)),
            [change(true)]
        );
        assert_eq!(
            filter.release(options, KEY, KeyKind::Other, millis(500)),
            [change(false)]
        );
    }

    #[test]
    fn bounce_keys_ignore_quick_repeats_of_the_same_key() {
        let options = Options {
            bounce: Some(millis(300)),
            ..Options::default()
        };
        let mut filter = KeyFilter::default();
        let mut tap = |key, at| {
            let Press::Changes(changes) = filter.press(options, key, KeyKind::Other, millis(at))
            else {
                panic!("bounce keys do not wait");
            };
            let released = filter.release(options, key, KeyKind::Other, millis(at + 10));
            assert_eq!(changes.len(), released.len());
            changes.len()
        };
        assert_eq!(tap(KEY, 0), 1);
        assert_eq!(tap(KEY, 100), 0);
        assert_eq!(tap('b', 120), 1);
        assert_eq!(tap(KEY, 500), 1);
    }
}
