//! Where a batch of packets is cut: between whole messages, never inside one.

use tutti_ump::Ump;
use tutti_ump::assembler::messages;

/// How many packets of `packets`, from the first, are whole messages that together weigh at most
/// `limit`, where `weight` is what one packet counts for (a packet, or its words). A message of
/// several packets (a System Exclusive message) counts the sum of its packets and is taken whole
/// or not at all; the first message that does not fit ends the prefix, so what follows it is
/// not taken either.
pub(crate) fn whole_messages(
    packets: &[Ump],
    limit: usize,
    weight: impl Fn(&Ump) -> usize,
) -> usize {
    let mut taken = 0;
    let mut used = 0usize;
    for message in messages(packets, |ump| *ump) {
        let cost: usize = message.iter().map(&weight).sum();
        match used.checked_add(cost) {
            Some(total) if total <= limit => {
                used = total;
                taken += message.len();
            }
            _ => break,
        }
    }
    taken
}

#[cfg(test)]
mod tests;
