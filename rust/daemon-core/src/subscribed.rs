//! An app's answer as it subscribes, made off the host's lock and sent under it: what it says is checked there against
//! what the look has published and what the app may see by then.

use std::{ops::Deref, sync::Arc};

/// How many times the answer's made again off the lock before it's made under it.
const REMADE: usize = 2;

/// The answer to send, the lock it's to be sent under (as the look publishes under it), and whether the listing it's
/// made of is one the look hasn't published.
/// listing: as the subscribe read it; seen: the last published as it did; view: what else the answer's made of (the
/// host's Info, what the app may do with each chat listed), as it was then. now: the last published, and the view of
/// a listing, as they are.
/// A look that's published a newer listing since told this app among the others: that one's what it's answered with,
/// never the older one after it. Made again off the lock where anything's newer, under it if it still is after REMADE.
pub(crate) fn settled<S, G: Deref<Target = S>, L, V: PartialEq, A>(
    lock: impl Fn() -> G,
    (last, view_of): (impl Fn(&S) -> Arc<L>, impl Fn(&S, &Arc<L>) -> V),
    (mut listing, mut seen, mut view): (Arc<L>, Arc<L>, V),
    make: impl Fn(&V, &Arc<L>) -> A,
) -> (A, G, bool) {
    for tries in 0.. {
        let answer = make(&view, &listing);
        let held = lock();
        let published = last(&held);
        let newer = !Arc::ptr_eq(&published, &seen);
        if newer {
            listing = published.clone();
            seen = published.clone();
        }
        let view_now = view_of(&held, &listing);
        if !newer && view_now == view {
            let unpublished = !Arc::ptr_eq(&listing, &published);
            return (answer, held, unpublished);
        }
        view = view_now;
        if tries == REMADE {
            let unpublished = !Arc::ptr_eq(&listing, &published);
            return (make(&view, &listing), held, unpublished);
        }
    }
    unreachable!("made under the lock after REMADE")
}

#[cfg(test)]
mod tests {
    use std::{cell::Cell, sync::Mutex};

    use super::*;

    /// What's published and the view, as a host's lock keeps them.
    type State = (Arc<Vec<u32>>, u32);

    /// The answer made from `listing`, `during` run with the lock free each time it's made: what it says, whether it's
    /// one not published, how often it was made.
    fn answered(listing: Vec<u32>, state: State, during: impl Fn(usize, &mut State)) -> ((u32, Vec<u32>), bool, usize) {
        let (seen, view) = state.clone();
        let host = Mutex::new(state);
        let made = Cell::new(0);
        let listing = if listing == *seen { seen.clone() } else { Arc::new(listing) };
        let (answer, held, unpublished) = settled(
            || host.lock().unwrap(),
            (|s: &State| s.0.clone(), |s: &State, _: &Arc<Vec<u32>>| s.1),
            (listing, seen, view),
            |view, listing| {
                made.set(made.get() + 1);
                // (made under the lock: nothing changes then)
                if let Ok(mut state) = host.try_lock() {
                    during(made.get(), &mut state);
                }
                (*view, listing.to_vec())
            },
        );
        drop(held);
        (answer, unpublished, made.get())
    }

    #[test]
    fn what_was_read_is_sent_when_nothing_newer_is_published() {
        assert_eq!(answered(vec![1], (Arc::new(vec![1]), 0), |_, _| {}), ((0, vec![1]), false, 1));
        // (read before the look has seen it: the look's to tell every app, this one too, should it change back)
        assert_eq!(answered(vec![2], (Arc::new(vec![1]), 0), |_, _| {}), ((0, vec![2]), true, 1));
    }

    #[test]
    fn a_newer_listing_published_meanwhile_is_sent_not_the_older_one() {
        let publish = |n: usize, s: &mut State| {
            if n == 1 {
                s.0 = Arc::new(vec![3]);
            }
        };
        assert_eq!(answered(vec![2], (Arc::new(vec![1]), 0), publish), ((0, vec![3]), false, 2));
    }

    #[test]
    fn only_what_it_may_see_by_then_is_sent() {
        assert_eq!(answered(vec![1], (Arc::new(vec![1]), 0), |n, s| s.1 = n.min(1) as u32), ((1, vec![1]), false, 2));
    }

    #[test]
    fn one_always_overtaken_is_made_under_the_lock() {
        let made = answered(vec![0], (Arc::new(vec![0]), 0), |n, s| s.0 = Arc::new(vec![n as u32]));
        assert_eq!(made, ((0, vec![REMADE as u32 + 1]), false, REMADE + 2));
    }
}
