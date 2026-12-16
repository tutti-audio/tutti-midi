use super::*;

fn queued(queue: &Queue<u32>) -> Vec<u32> {
    queue.iter().copied().collect()
}

/// Odd numbers rank 1 and even ones 0.
fn odd(n: &u32) -> u8 {
    u8::from(n % 2 == 1)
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

/// An item of rank 0 that finds the queue full is refused and counted `lost`; what was queued stays.
#[test]
fn an_item_of_rank_0_past_the_cap_is_lost_and_the_queued_ones_stay() {
    let mut queue = Queue::new(2);
    for n in [2, 4, 6, 8] {
        queue.push(n, odd);
    }
    assert_eq!(queued(&queue), [2, 4]);
    assert_eq!(queue.lost(), Losses::lost(2));
}

/// An item of rank 1 evicts the oldest item of rank 0, and counts it `evicted`.
#[test]
fn an_item_evicts_the_oldest_item_of_a_lower_rank() {
    let mut queue = Queue::new(3);
    for n in [2, 4, 6, 1] {
        queue.push(n, odd);
    }
    assert_eq!(queued(&queue), [4, 6, 1]);
    assert_eq!(queue.lost(), Losses::evicted(1));
}

/// When every item has its rank the oldest is evicted, so an item above rank 0 is never refused.
#[test]
fn an_item_above_rank_0_evicts_the_oldest_when_all_have_its_rank() {
    let mut queue = Queue::new(2);
    for n in [1, 3, 5] {
        queue.push(n, odd);
    }
    assert_eq!(queued(&queue), [3, 5]);
    assert_eq!(queue.lost(), Losses::evicted(1));
}

/// With every item at rank 0 the queue only refuses: this is the browser's.
#[test]
fn with_every_item_at_rank_0_a_full_queue_only_refuses() {
    let mut queue = Queue::new(1);
    queue.push(1, |_| 0);
    queue.push(3, |_| 0);
    assert_eq!(queued(&queue), [1]);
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

/// An item never evicts one that ranks above it: it is dropped instead, and the queue stays as it was.
#[test]
fn an_item_never_evicts_a_higher_rank_it_is_dropped() {
    let rank = |n: &u32| u8::try_from(*n).unwrap();
    let mut queue = Queue::new(2);
    for n in [2, 2, 1] {
        queue.push(n, rank);
    }
    assert_eq!(queued(&queue), [2, 2]);
    assert_eq!(queue.lost(), Losses::lost(1));
}

/// The lowest rank goes first, then the next, oldest first within a rank.
#[test]
fn the_lowest_rank_is_evicted_first_and_the_oldest_of_it() {
    let rank = |n: &u32| u8::try_from(n / 10).unwrap();
    let mut queue = Queue::new(3);
    for n in [21, 11, 12, 22] {
        queue.push(n, rank);
    }
    assert_eq!(queued(&queue), [21, 12, 22]);
    assert_eq!(queue.lost(), Losses::evicted(1));
}
