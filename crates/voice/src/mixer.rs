// Adapted from Serein (https://github.com/ViceVerse-cz/Serein) at commit a0e72cc,
// file `crates/discord-voice/src/mixer.rs`.
// Copyright (c) 2026 Serein contributors. Licensed under MIT OR Apache-2.0; Qucord's
// modifications are under the same terms. See crates/voice/NOTICE.md.
//! One bounded decoder and reorder window per authenticated remote speaker.
//!
//! Qucord: a lost packet is rebuilt from the next one's in-band FEC when it is here.
use crate::{Frame, crypto::MAX_PARTICIPANTS, jitter::Jitter};
use opus2::{Channels, Decoder};

struct Speaker {
    user: u64,
    ssrc: u32,
    decoder: Decoder,
    jitter: Jitter,
    pcm: Box<[f32; 5760]>,
    offset: usize,
    length: usize,
    activity: u8,
    /// Qucord diagnostics: an Opus decode failure / oversize packet was already logged
    /// for this binding; further ones are only counted.
    decode_failed: bool,
    oversize_logged: bool,
    /// Qucord diagnostics: this report window's packets accepted into the reorder window,
    /// decodes that succeeded, decodes that failed, ticks with non-zero decoded samples.
    pushed: u32,
    decoded: u32,
    decode_errors: u32,
    audible_ticks: u32,
}
/// One speaker's audio counters since the previous 30 s report.
pub(crate) struct SpeakerStat {
    pub user: u64,
    pub ssrc: u32,
    pub pushed: u32,
    pub decoded: u32,
    pub decode_errors: u32,
    pub audible_ticks: u32,
}
#[derive(Default)]
pub(crate) struct Mixer {
    speakers: Vec<Speaker>,
}
/// First bytes of a media payload, for the log (never the whole packet).
pub(crate) fn hex_prefix(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut out = String::new();
    for (index, byte) in bytes.iter().take(12).enumerate() {
        if index != 0 {
            out.push(' ');
        }
        let _ = write!(out, "{byte:02x}");
    }
    out
}
impl Mixer {
    /// Bind `ssrc` to `user`. Qucord: announcing a speaker can never fail the call.
    /// A stale binding (the same SSRC from a previous connection, or the user's old
    /// SSRC) is replaced, and a full table drops its quietest entry: a voice that
    /// started talking is always heard. Returns whether the binding changed.
    pub fn announce(&mut self, user: u64, ssrc: u32) -> bool {
        if user == 0 || ssrc == 0 {
            return false;
        }
        if self
            .speakers
            .iter()
            .any(|s| s.user == user && s.ssrc == ssrc)
        {
            return false;
        }
        // Qucord diagnostics: an SSRC stolen from another speaker, or a speaker moved to a
        // new SSRC, explains why audio addressed to the old binding would never be heard.
        let previous_user = self.speakers.iter().find(|s| s.ssrc == ssrc).map(|s| s.user);
        let previous_ssrc = self.speakers.iter().find(|s| s.user == user).map(|s| s.ssrc);
        match (previous_user, previous_ssrc) {
            (Some(other), _) if other != user => {
                log::info!("voice: SSRC {ssrc} rebound from user {other} to user {user}");
            }
            (_, Some(old)) => {
                log::info!("voice: speaker user {user} moved to SSRC {ssrc} (was {old})");
            }
            _ => log::info!("voice: speaker user {user} announced on SSRC {ssrc}"),
        }
        self.speakers.retain(|s| s.user != user && s.ssrc != ssrc);
        if self.speakers.len() >= MAX_PARTICIPANTS - 1
            && let Some((index, _)) = self
                .speakers
                .iter()
                .enumerate()
                .min_by_key(|(_, speaker)| speaker.activity)
        {
            self.speakers.swap_remove(index);
        }
        let Ok(decoder) = Decoder::new(48_000, Channels::Mono) else {
            return false;
        };
        self.speakers.push(Speaker {
            user,
            ssrc,
            decoder,
            jitter: Jitter::default(),
            pcm: Box::new([0.0; 5760]),
            offset: 0,
            length: 0,
            activity: 0,
            decode_failed: false,
            oversize_logged: false,
            pushed: 0,
            decoded: 0,
            decode_errors: 0,
            audible_ticks: 0,
        });
        true
    }
    /// Qucord diagnostics: per-speaker counters for the 30 s report, then reset. Every
    /// bound speaker is listed, including ones with `pushed == 0`: that says whether the
    /// voice server sent any media for them at all.
    pub fn take_stats(&mut self) -> Vec<SpeakerStat> {
        self.speakers
            .iter_mut()
            .map(|s| {
                let stat = SpeakerStat {
                    user: s.user,
                    ssrc: s.ssrc,
                    pushed: s.pushed,
                    decoded: s.decoded,
                    decode_errors: s.decode_errors,
                    audible_ticks: s.audible_ticks,
                };
                s.pushed = 0;
                s.decoded = 0;
                s.decode_errors = 0;
                s.audible_ticks = 0;
                stat
            })
            .collect()
    }
    pub fn remove(&mut self, user: u64) {
        let before = self.speakers.len();
        self.speakers.retain(|s| s.user != user);
        if self.speakers.len() != before {
            log::info!("voice: speaker user {user} removed from the mixer");
        }
    }
    pub fn user(&self, ssrc: u32) -> Option<u64> {
        self.speakers
            .iter()
            .find(|s| s.ssrc == ssrc)
            .map(|s| s.user)
    }
    pub fn push(&mut self, ssrc: u32, sequence: u16, opus: Vec<u8>) {
        if let Some(speaker) = self.speakers.iter_mut().find(|s| s.ssrc == ssrc) {
            // An Opus packet cannot exceed 1275 bytes; anything larger used to be dropped
            // inside the reorder window without a trace.
            if opus.len() > 1275 {
                crate::health::count(&crate::health::PACKETS_OVERSIZE);
                if !speaker.oversize_logged {
                    speaker.oversize_logged = true;
                    log::warn!(
                        "voice: media for user {} (SSRC {}) is {} bytes, over the 1275-byte Opus limit; dropped [{}]",
                        speaker.user, speaker.ssrc, opus.len(), hex_prefix(&opus)
                    );
                }
                return;
            }
            speaker.pushed += 1;
            speaker.jitter.push(sequence, opus);
        }
    }
    pub fn clear(&mut self) {
        for speaker in &mut self.speakers {
            speaker.jitter.clear();
            speaker.pcm.fill(0.0);
            speaker.offset = 0;
            speaker.length = 0;
            speaker.activity = 0;
        }
    }
    pub fn speaking(&self) -> impl Iterator<Item = u64> + '_ {
        self.speakers
            .iter()
            .filter(|s| s.activity > 0)
            .map(|s| s.user)
    }
    /// Someone is talking and heard: not turned all the way down (a local mute is volume 0).
    pub fn heard_speaking(&self, volumes: &[(u64, u16)]) -> bool {
        self.speakers.iter().any(|s| {
            s.activity > 0
                && volumes
                    .iter()
                    .take(64)
                    .find(|(user, _)| *user == s.user)
                    .is_none_or(|(_, percent)| *percent > 0)
        })
    }
    /// Mix one 20ms frame, preserving up to 120ms packets without bursting playback queues.
    #[cfg(test)]
    pub fn pop(&mut self) -> (Option<Frame>, bool) {
        self.pop_with_volumes(&[])
    }
    pub fn pop_with_volumes(&mut self, volumes: &[(u64, u16)]) -> (Option<Frame>, bool) {
        let mut output = [0.0; 960];
        let mut active = false;
        let mut heard = false;
        for speaker in &mut self.speakers {
            let gain = f32::from(
                volumes
                    .iter()
                    .take(64)
                    .find(|(user, _)| *user == speaker.user)
                    .map_or(100, |(_, percent)| (*percent).min(200)),
            ) / 100.0;
            let mut energy = 0.0;
            let mut filled = 0;
            let mut decoded = 0;
            while filled < output.len() {
                if speaker.offset == speaker.length {
                    // The shortest supported packet is 2.5ms: at most eight decodes per tick.
                    if decoded == 8 {
                        break;
                    }
                    let Some(opus) = speaker.jitter.pop() else {
                        break;
                    };
                    decoded += 1;
                    let limit = if opus.is_empty() {
                        // Preserve the lost packet duration; long concealment drains over 20ms ticks.
                        speaker
                            .decoder
                            .get_last_packet_duration()
                            .unwrap_or(960)
                            .clamp(120, 5760) as usize
                    } else {
                        speaker.pcm.len()
                    };
                    // A lost packet whose successor is already here: Opus rebuilds it from
                    // the redundant copy senders put in the next packet (in-band FEC, as
                    // Discord's clients send it), better than guessing it from the past.
                    // A successor it can't decode falls back to plain concealment.
                    let rebuilt = if opus.is_empty() {
                        speaker
                            .jitter
                            .fec_source()
                            .and_then(|next| speaker.decoder.decode_float(next, &mut speaker.pcm[..limit], true).ok())
                    } else {
                        None
                    };
                    if rebuilt.is_some() {
                        crate::health::count(&crate::health::FEC_REBUILT);
                    }
                    let length = if let Some(rebuilt) = rebuilt {
                        rebuilt
                    } else {
                        match speaker.decoder.decode_float(&opus, &mut speaker.pcm[..limit], false) {
                            Ok(length) => length,
                            Err(error) => {
                                // Qucord: this used to `continue` in silence, so a speaker
                                // whose media would not decode never lit up, made no sound
                                // and left no trace anywhere. Count it and name them once.
                                crate::health::count(&crate::health::DECODE_FAILED);
                                speaker.decode_errors += 1;
                                if !speaker.decode_failed {
                                    speaker.decode_failed = true;
                                    log::warn!(
                                        "voice: Opus decode failed for user {} (SSRC {}): {} bytes [{}], {error:?}; further failures are counted in the health line",
                                        speaker.user, speaker.ssrc, opus.len(), hex_prefix(&opus)
                                    );
                                }
                                continue;
                            }
                        }
                    };
                    speaker.offset = 0;
                    speaker.length = length;
                    if !opus.is_empty() {
                        speaker.decoded += 1;
                    }
                    heard |= !opus.is_empty() && opus != davey::OPUS_SILENCE_PACKET;
                }
                let count = (output.len() - filled).min(speaker.length - speaker.offset);
                for (mixed, sample) in output[filled..filled + count]
                    .iter_mut()
                    .zip(&speaker.pcm[speaker.offset..speaker.offset + count])
                {
                    if sample.is_finite() {
                        *mixed += sample * gain;
                        energy += sample * sample;
                    }
                }
                speaker.offset += count;
                filled += count;
                active |= count != 0;
            }
            if energy > 0.0 && energy.is_finite() {
                speaker.audible_ticks += 1;
            }
            speaker.activity = crate::activity::hold(energy, speaker.activity);
        }
        // Many people talking at once are hard-limited, not compressed.
        output
            .iter_mut()
            .for_each(|sample| *sample = sample.clamp(-1.0, 1.0));
        (active.then_some(output), heard)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use opus2::{Application, Encoder};
    fn opus(frequency: f32) -> Vec<u8> {
        let mut encoder = Encoder::new(48_000, Channels::Mono, Application::Voip).unwrap();
        let pcm: Frame = std::array::from_fn(|i| (i as f32 * frequency).sin() * 0.2);
        let mut encoded = [0; 1275];
        let length = encoder.encode_float(&pcm, &mut encoded).unwrap();
        encoded[..length].to_vec()
    }
    #[test]
    fn independent_streams_mix_on_one_clock_and_release_on_leave() {
        let mut together = Mixer::default();
        let mut alice = Mixer::default();
        let mut bob = Mixer::default();
        for (user, ssrc, single, frequency) in [(1, 11, &mut alice, 0.03), (2, 22, &mut bob, 0.08)]
        {
            assert!(together.announce(user, ssrc));
            assert!(single.announce(user, ssrc));
            // Same sequence from separate SSRCs must never collide or share decoder state.
            let packet = opus(frequency);
            together.push(ssrc, 7, packet.clone());
            single.push(ssrc, 7, packet);
        }
        for _ in 0..2 {
            assert!(together.pop().0.is_none());
            assert!(alice.pop().0.is_none());
            assert!(bob.pop().0.is_none());
        }
        let mixed = together.pop().0.unwrap();
        let a = alice.pop().0.unwrap();
        let b = bob.pop().0.unwrap();
        assert!(a.iter().any(|s| s.abs() > 0.01));
        assert!(b.iter().any(|s| s.abs() > 0.01));
        for i in 0..960 {
            assert!((mixed[i] - (a[i] + b[i]).clamp(-1.0, 1.0)).abs() < 0.0001);
        }
        together.remove(1);
        assert_eq!(together.user(11), None);
        // A stale SSRC owner (rejoin, reused SSRC) is replaced, never an error: the
        // speaker who announced it last owns it, and the old owner's binding is gone.
        assert!(together.announce(1, 11));
        assert_eq!(together.user(11), Some(1));
        assert!(together.announce(3, 11));
        assert_eq!(together.user(11), Some(3));
        assert_eq!(together.speakers.iter().filter(|s| s.ssrc == 11).count(), 1);
        // A speaker changing SSRC gives up the old one.
        assert!(together.announce(3, 33));
        assert_eq!(together.user(11), None);
        assert_eq!(together.user(33), Some(3));
        together.clear();
        assert!(together.pop().0.is_none());
        // Cleared speakers keep their binding but hold no buffered audio.
        assert_eq!(together.user(33), Some(3));
        for user in 4..(crate::crypto::MAX_PARTICIPANTS as u64 + 4) {
            together.announce(user, user as u32 + 100);
        }
        assert_eq!(together.speakers.len(), crate::crypto::MAX_PARTICIPANTS - 1);
        // Over the budget the quietest entry is evicted; the newcomer is heard.
        assert!(together.announce(1000, 1100));
        assert_eq!(together.speakers.len(), crate::crypto::MAX_PARTICIPANTS - 1);
        assert_eq!(together.user(1100), Some(1000));

        {
            let mut mixer = Mixer::default();
            assert!(mixer.announce(1, 11));
            assert!(mixer.announce(2, 22));
            for (volumes, expected) in [
                (vec![], 0.3),
                (vec![(1, 0)], 0.2),
                (vec![(1, 50), (2, 200)], 0.45),
                (vec![(1, 200), (2, 0)], 0.2),
                (vec![(1, 0), (2, 0)], 0.0),
                (vec![(99, 0)], 0.3),
                (vec![(1, u16::MAX)], 0.4),
            ] {
                for speaker in &mut mixer.speakers {
                    speaker.pcm.fill(speaker.user as f32 * 0.1);
                    speaker.offset = 0;
                    speaker.length = 960;
                }
                let frame = mixer.pop_with_volumes(&volumes).0.unwrap();
                assert!(
                    frame
                        .iter()
                        .all(|sample| (*sample - expected).abs() < 0.0001)
                );
                assert_eq!(mixer.speaking().count(), 2);
            }
            for speaker in &mut mixer.speakers {
                speaker.pcm.fill(0.8);
                speaker.offset = 0;
            }
            assert!(
                mixer
                    .pop_with_volumes(&[(1, 200)])
                    .0
                    .unwrap()
                    .iter()
                    .all(|s| *s == 1.0)
            );
        }
    }
    #[test]
    fn short_packets_fill_realtime_ticks_without_silence_or_reorder_starvation() {
        for samples in [120, 240, 480, 960, 2880] {
            let mut mixer = Mixer::default();
            assert!(mixer.announce(1, 11));
            let mut encoder = Encoder::new(48_000, Channels::Mono, Application::Audio).unwrap();
            let mut reference = Decoder::new(48_000, Channels::Mono).unwrap();
            let mut expected = std::collections::VecDeque::new();
            let mut sequence = 0;
            let mut played = 0;
            for tick in 0..18 {
                // Packets arrive at their actual duration, before the shared 20ms playout tick.
                let packets = if samples <= 960 {
                    960 / samples
                } else {
                    usize::from(tick % 3 == 0)
                };
                for _ in 0..packets {
                    let pcm: Vec<_> = (0..samples)
                        .map(|index| {
                            ((usize::from(sequence) * samples + index) as f32 * 0.037).sin() * 0.2
                        })
                        .collect();
                    let mut encoded = [0; 1275];
                    let len = encoder.encode_float(&pcm, &mut encoded).unwrap();
                    let packet = &encoded[..len];
                    let mut decoded = [0.0; 5760];
                    let length = reference.decode_float(packet, &mut decoded, false).unwrap();
                    assert_eq!(length, samples);
                    expected.extend(decoded[..length].iter().copied());
                    mixer.push(11, sequence, packet.to_vec());
                    sequence = sequence.wrapping_add(1);
                }
                if let Some(frame) = mixer.pop().0 {
                    played += 1;
                    for actual in frame {
                        let expected = expected
                            .pop_front()
                            .expect("playout cannot outrun received PCM");
                        assert!(
                            (actual - expected).abs() < 0.0001,
                            "duration={samples} tick={tick}"
                        );
                    }
                }
            }
            assert!(
                played >= 16,
                "duration={samples}: short packets must not starve"
            );
        }
    }

    #[test]
    fn packet_loss_preserves_short_and_long_packet_timing() {
        for samples in [240, 2880, 5760] {
            let mut mixer = Mixer::default();
            assert!(mixer.announce(1, 11));
            let mut encoder = Encoder::new(48_000, Channels::Mono, Application::Audio).unwrap();
            encoder.set_bitrate(opus2::Bitrate::Bits(32_000)).unwrap();
            let mut reference = Decoder::new(48_000, Channels::Mono).unwrap();
            let mut expected = Vec::new();
            for sequence in 0..4 {
                let mut encoded = [0; 1275];
                let input: Vec<f32> = (0..samples.min(2880))
                    .map(|i| (i as f32 * 0.037).sin() * 0.2)
                    .collect();
                let mut len = encoder.encode_float(&input, &mut encoded).unwrap();
                if samples == 5760 {
                    // A valid 120ms Opus packet can aggregate two matching 60ms packets.
                    let packet = encoded[..len].to_vec();
                    len = opus2::Repacketizer::new()
                        .unwrap()
                        .combine(&[&packet, &packet], &mut encoded)
                        .unwrap();
                }
                let mut decoded = vec![0.0; samples];
                let packet = if sequence == 1 {
                    &[][..]
                } else {
                    &encoded[..len]
                };
                assert_eq!(
                    reference.decode_float(packet, &mut decoded, false).unwrap(),
                    samples
                );
                expected.extend(decoded);
                if sequence != 1 {
                    mixer.push(11, sequence, packet.to_vec());
                }
            }
            assert!(mixer.pop().0.is_none());
            assert!(mixer.pop().0.is_none());
            for expected in expected.as_chunks::<960>().0 {
                let frame = mixer.pop().0.expect("one 20ms frame per playout tick");
                for (actual, expected) in frame.iter().zip(expected) {
                    assert!(
                        (actual - expected).abs() < 0.0001,
                        "packet duration={samples}"
                    );
                }
            }
        }
    }
}
