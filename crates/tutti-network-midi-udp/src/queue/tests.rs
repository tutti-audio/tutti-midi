use super::*;

fn queued(queue: &Queue<u32>) -> Vec<u32> {
    queue.iter().copied().collect()
}

#[test]
fn items_come_out_oldest_first() {
    let mut queue = Queue::new(3);
    for n in [2, 4, 6] {
        queue.push(n);
    }
    assert_eq!(
        std::iter::from_fn(|| queue.pop()).collect::<Vec<_>>(),
        [2, 4, 6]
    );
    assert_eq!(queue.lost(), Losses::ZERO);
}

/// An item that finds the queue full is refused and counted `lost`; what was queued stays.
#[test]
fn an_item_past_the_cap_is_lost_and_the_queued_ones_stay() {
    let mut queue = Queue::new(2);
    for n in [2, 4, 6, 8] {
        queue.push(n);
    }
    assert_eq!(queued(&queue), [2, 4]);
    assert_eq!(queue.lost(), Losses::lost(2));
}

/// The room is taken when the queue is built and the queue never grows past it.
#[test]
fn the_queue_never_grows_past_the_room_it_took() {
    let mut queue = Queue::new(4);
    let room = queue.items.capacity();
    for n in 0..100 {
        queue.push(n);
    }
    assert_eq!(queue.items.capacity(), room);
    assert_eq!(queue.items.len(), 4);
}
