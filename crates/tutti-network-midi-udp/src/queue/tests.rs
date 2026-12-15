use super::*;

fn held(queue: &Queue<u32>) -> Vec<u32> {
    queue.iter().copied().collect()
}

/// Odd numbers are protected.
fn odd(n: &u32) -> bool {
    n % 2 == 1
}

#[test]
fn items_come_out_oldest_first() {
    let mut queue = Queue::new(3);
    for n in [2, 4, 6] {
        queue.push(n, odd);
    }
    assert_eq!(
        std::iter::from_fn(|| queue.pop()).collect::<Vec<_>>(),
        [2, 4, 6]
    );
    assert_eq!(queue.lost(), Losses::ZERO);
}

/// An unprotected item that finds the queue full is refused and counted `lost`; what is held stays.
#[test]
fn an_unprotected_item_past_the_cap_is_lost_and_the_held_ones_stay() {
    let mut queue = Queue::new(2);
    for n in [2, 4, 6, 8] {
        queue.push(n, odd);
    }
    assert_eq!(held(&queue), [2, 4]);
    assert_eq!(queue.lost(), Losses::lost(2));
}

/// A protected item evicts the oldest unprotected one, and counts it `evicted`.
#[test]
fn a_protected_item_evicts_the_oldest_unprotected_one() {
    let mut queue = Queue::new(3);
    for n in [2, 4, 6, 1] {
        queue.push(n, odd);
    }
    assert_eq!(held(&queue), [4, 6, 1]);
    assert_eq!(queue.lost(), Losses::evicted(1));
}

/// When every item is protected the oldest is evicted, so a protected item is never refused.
#[test]
fn a_protected_item_evicts_the_oldest_when_all_are_protected() {
    let mut queue = Queue::new(2);
    for n in [1, 3, 5] {
        queue.push(n, odd);
    }
    assert_eq!(held(&queue), [3, 5]);
    assert_eq!(queue.lost(), Losses::evicted(1));
}

/// With nothing protected the queue only refuses: this is the browser's.
#[test]
fn with_nothing_protected_a_full_queue_only_refuses() {
    let mut queue = Queue::new(1);
    queue.push(1, |_| false);
    queue.push(3, |_| false);
    assert_eq!(held(&queue), [1]);
    assert_eq!(queue.lost(), Losses::lost(1));
}

/// The room is taken when the queue is built and the queue never grows past it.
#[test]
fn the_queue_never_grows_past_the_room_it_took() {
    let mut queue = Queue::new(4);
    let room = queue.items.capacity();
    for n in 0..100 {
        queue.push(n, odd);
    }
    assert_eq!(queue.items.capacity(), room);
    assert_eq!(queue.items.len(), 4);
}
