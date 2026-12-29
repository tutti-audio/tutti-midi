//! What a call sends to a port: the packets given, in the version of MIDI that the port speaks.

use std::borrow::Cow;

use tutti_midi_os::tutti_ump::midi1::system::{self, RealTime};
use tutti_midi_os::tutti_ump::translation::{Translation, Translator, TranslatorChannel};
use tutti_midi_os::tutti_ump::{Group, Message, MessageType, Midi1Messages, Ump};
use tutti_midi_os::tutti_units::Losses;

/// What stands for a packet in the MIDI 1.0 Protocol (M2-104 Appendix D.2).
pub(super) enum Midi1Form {
    /// It is no MIDI 2.0 Channel Voice message, and goes as it is.
    AsGiven,
    /// These messages, in this order.
    Messages(Midi1Messages),
    /// MIDI 1.0 has no such message.
    Missing,
}

/// The one translation to MIDI 1.0, of what a call sends and of the ends of notes.
pub(super) fn midi1_form(packet: Ump) -> Midi1Form {
    match packet.decode() {
        Ok(message @ Message::Midi2ChannelVoice(..)) => message
            .to_midi1_messages(Translation::Default)
            .map_or(Midi1Form::Missing, Midi1Form::Messages),
        _ => Midi1Form::AsGiven,
    }
}

/// The packets of one call, in the version of MIDI that the port speaks.
pub(super) struct Outgoing<'a> {
    /// Borrowed where they are those given.
    pub(super) packets: Cow<'a, [Ump]>,
    /// The packets given that have no form in that version, and what the translator dropped.
    losses: Losses,
    /// The channels of the translator as they were, of each Group that the call changed.
    channels_before: Vec<(Group, [TranslatorChannel; 16])>,
}

impl<'a> Outgoing<'a> {
    /// Translates `packets` for a port that speaks MIDI 1.0 (`is_midi1`), or for the one that
    /// `translator` is of, which speaks MIDI 2.0. For neither they stay as given.
    ///
    /// The translator has read them then: [`accept`](Self::accept) or [`undo`](Self::undo) says
    /// whether it stays so.
    pub(super) fn new(
        packets: &'a [Ump],
        is_midi1: bool,
        translator: Option<&mut Translator>,
    ) -> Self {
        let mut outgoing = Self {
            packets: Cow::Borrowed(packets),
            losses: Losses::ZERO,
            channels_before: Vec::new(),
        };
        let has_type = |message_type| {
            let mut packets = packets.iter();
            packets.any(|packet| packet.message_type() == message_type)
        };
        if is_midi1 {
            if has_type(MessageType::Midi2ChannelVoice) {
                outgoing.translate_to_midi1(packets);
            }
        } else if let Some(translator) = translator
            && has_type(MessageType::Midi1ChannelVoice)
        {
            outgoing.translate_to_midi2(packets, translator);
        }
        outgoing
    }

    fn translate_to_midi1(&mut self, packets: &[Ump]) {
        let mut translated = Vec::with_capacity(packets.len());
        for &packet in packets {
            match midi1_form(packet) {
                Midi1Form::AsGiven => translated.push(packet),
                Midi1Form::Messages(messages) => translated.extend(messages.map(Ump::from)),
                Midi1Form::Missing => self.losses += Losses::refused(1),
            }
        }
        self.packets = Cow::Owned(translated);
    }

    fn translate_to_midi2(&mut self, packets: &[Ump], translator: &mut Translator) {
        let losses_before = translator.losses();
        let mut translated = Vec::with_capacity(packets.len());
        for &packet in packets {
            let is_midi1_voice = packet.message_type() == MessageType::Midi1ChannelVoice;
            if !is_midi1_voice && !is_system_reset(packet) {
                translated.push(packet);
                continue;
            }
            if let Some(group) = packet.group()
                && !self.channels_before.iter().any(|&(kept, _)| kept == group)
            {
                let channels = translator.group_channels(group);
                self.channels_before.push((group, channels));
            }
            translated.extend(translator.push(packet));
        }
        self.losses = translator.losses().saturating_sub(losses_before);
        self.packets = Cow::Owned(translated);
    }

    /// The port took the call. Returns what of it was not sent.
    pub(super) fn accept(self, translator: Option<&mut Translator>) -> Losses {
        let mut losses = self.losses;
        // Where nothing was translated, the translator has yet to hear of a System Reset.
        if let (Cow::Borrowed(packets), Some(translator)) = (&self.packets, translator) {
            let losses_before = translator.losses();
            for &packet in packets.iter().filter(|&&packet| is_system_reset(packet)) {
                // It goes out as given.
                let _ = translator.push(packet);
            }
            losses += translator.losses().saturating_sub(losses_before);
        }
        losses
    }

    /// The port refused the call: the translator is as before it.
    pub(super) fn undo(self, translator: Option<&mut Translator>) {
        if let Some(translator) = translator {
            for (group, channels) in &self.channels_before {
                translator.set_group_channels(*group, channels);
            }
        }
    }
}

fn is_system_reset(packet: Ump) -> bool {
    packet.message_type() == MessageType::System
        && matches!(
            packet.decode(),
            Ok(Message::System(
                _,
                system::Message::RealTime(RealTime::Reset)
            ))
        )
}
