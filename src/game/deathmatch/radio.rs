use std::{
    collections::{HashMap, VecDeque},
    sync::Arc,
};

use super::{Match, Mode, allied, distance_squared};
use crate::{
    map::{Map, Vec3},
    props::characters::VoiceGroup,
    sound::{SoundEvents, Wave},
};

#[derive(Clone, Copy)]
pub(super) enum Call {
    Team(usize, f32),
    FriendlyFire,
    Taunt,
}

#[derive(Default)]
pub(super) struct Radio {
    queue: VecDeque<(Message, bool, f32)>,
    active: Option<Playing>,
    frags: VecDeque<(f32, String)>,
    last: HashMap<(usize, usize), f32>,
    next_scan: f32,
}

pub(super) struct Message {
    pub speaker: usize,
    pub text: String,
    pub location: Option<String>,
    wave: Option<Arc<Wave>>,
}

struct Playing {
    message: Message,
    started: f32,
    expires: f32,
}

impl Radio {
    fn most_recent(&self, speaker: usize, key: usize) -> f32 {
        self.last
            .get(&(speaker, key))
            .copied()
            .unwrap_or(f32::NEG_INFINITY)
    }

    fn push(&mut self, message: Message, priority: bool, time: f32) -> bool {
        if self.queue.len() >= 4 {
            if !priority {
                return false;
            }
            let Some(index) = self.queue.iter().rposition(|(_, important, _)| !important) else {
                return false;
            };
            self.queue.remove(index);
        }
        let entry = (message, priority, time + if priority { 12.0 } else { 6.0 });
        if priority {
            let index = self
                .queue
                .iter()
                .take_while(|(_, important, _)| *important)
                .count();
            self.queue.insert(index, entry);
        } else {
            self.queue.push_back(entry);
        }
        true
    }

    pub(super) fn update(&mut self, time: f32, sounds: &mut SoundEvents) {
        if self.active.as_ref().is_some_and(|clip| clip.expires > time) {
            return;
        }
        self.active = std::iter::from_fn(|| self.queue.pop_front())
            .find(|(_, _, expires)| time < *expires)
            .map(|(message, _, _)| {
                let duration = message
                    .wave
                    .as_ref()
                    .map_or(3.0, |wave| wave.duration().max(3.0));
                if let Some(wave) = &message.wave {
                    sounds.radio(wave.clone());
                }
                Playing {
                    message,
                    started: time,
                    expires: time + duration,
                }
            });
    }

    pub(super) fn caption(&self, time: f32) -> Option<&Message> {
        let clip = self.active.as_ref()?;
        (time < clip.expires).then_some(&clip.message)
    }

    pub(super) fn age(&self, time: f32) -> f32 {
        self.active.as_ref().map_or(0.0, |clip| time - clip.started)
    }

    pub(super) fn recent_frags(&self, time: f32) -> impl Iterator<Item = &str> + Clone {
        self.frags
            .iter()
            .filter(move |(expires, _)| *expires > time)
            .map(|(_, text)| text.as_str())
    }
}

impl Match {
    pub(super) fn report_frag(&mut self, victim: usize, owner: Option<usize>) {
        let name = self.fighter_label(victim);
        let message = match owner {
            Some(id) if id == victim => format!("{name} took themselves out"),
            Some(id) => format!("{} fragged {name}", self.fighter_label(id)),
            None => format!("{name} died"),
        };
        if self.radio.frags.len() == 3 {
            self.radio.frags.pop_front();
        }
        self.radio.frags.push_back((self.time + 5.0, message));
    }

    pub(super) fn say(&mut self, map: &Map, speaker: usize, call: Call) {
        let fighter = &self.fighters[speaker];
        if speaker == 0 {
            return;
        }
        let (key, wait, priority) = match call {
            Call::Team(index, wait) => (index, wait, matches!(index, 2 | 8 | 11 | 16)),
            Call::FriendlyFire => (32, 5.0, true),
            Call::Taunt => (33, 7.0, false),
        };
        if self.time - self.radio.most_recent(speaker, key) < wait {
            return;
        }
        let local = &self.fighters[0];
        if matches!(call, Call::Taunt) {
            if distance_squared(local.walker.position, fighter.walker.position) > 1200.0_f32.powi(2)
            {
                return;
            }
        } else if !allied(local.team, fighter.team) {
            return;
        }
        let Some((_, model)) = fighter.character(map) else {
            return;
        };
        let seed = speaker + usize::from(fighter.stats.kills) + self.time as usize;
        let line = match call {
            Call::Team(index, _) => model.voice.line(VoiceGroup::Team, index),
            Call::FriendlyFire => model.voice.variant(VoiceGroup::FriendlyFire, seed),
            Call::Taunt => model.voice.variant(VoiceGroup::Taunt, seed),
        };
        if let Some(line) = line
            && self.radio.push(
                Message {
                    speaker,
                    text: line.text.clone(),
                    location: map
                        .location_name(fighter.walker.position)
                        .map(str::to_owned),
                    wave: Some(line.wave.clone()),
                },
                priority,
                self.time,
            )
        {
            self.radio.last.insert((speaker, key), self.time);
        }
    }

    pub(super) fn report_capture(&mut self, speaker: usize, wave: Option<Arc<Wave>>) {
        self.radio.active = None;
        if self.radio.queue.len() >= 4 {
            self.radio.queue.pop_back();
        }
        let message = Message {
            speaker,
            text: "Flag captured".into(),
            location: None,
            wave,
        };
        self.radio
            .queue
            .push_front((message, true, self.time + 12.0));
    }

    pub(super) fn report_teammate_down(&mut self, map: &Map, victim: usize) {
        let down = &self.fighters[victim];
        let position = down.walker.position;
        if let Some(speaker) = self
            .fighters
            .iter()
            .enumerate()
            .skip(1)
            .find_map(|(id, bot)| {
                let eye = bot.camera(map).position;
                (bot.health > 0
                    && allied(bot.team, down.team)
                    && distance_squared(position, eye) < 1400.0_f32.powi(2)
                    && map.collision.ray(eye, position - eye).is_none())
                .then_some(id)
            })
        {
            self.say(map, speaker, Call::Team(5, 10.0));
        }
    }

    pub(super) fn radio_awareness(&mut self, map: &Map) {
        if !self.mode().team_based()
            || self.time < self.radio.next_scan
            || self.training_assault()
            || self.training_ctf()
        {
            return;
        }
        self.radio.next_scan = self.time + 0.45;
        for id in 1..self.fighters.len() {
            let bot = &self.fighters[id];
            if bot.health == 0 || !allied(bot.team, self.fighters[0].team) {
                continue;
            }
            let eye = bot.camera(map).position;
            let base = bot.team.and_then(|team| map.flag_bases[team]);
            let near_base = base.is_some_and(|point| {
                distance_squared(point, bot.walker.position) < 450.0_f32.powi(2)
            });
            let target = bot.bot.target.filter(|&i| {
                let enemy = &self.fighters[i];
                let delta = enemy.walker.position + Vec3(0.0, 0.0, 12.0) - eye;
                enemy.health > 0
                    && delta.dot(delta) < 1400.0_f32.powi(2)
                    && map.collision.ray(eye, delta).is_none()
            });
            let carrying = self.objectives.carries_flag(id);
            let escorting_player = self.objectives.carries_flag(0)
                && distance_squared(self.fighters[0].walker.position, bot.walker.position)
                    < 420.0_f32.powi(2)
                && map
                    .collision
                    .ray(eye, self.fighters[0].walker.position - eye)
                    .is_none();
            let call = if target.is_some() && (bot.health < 35 || (carrying && bot.health < 60)) {
                Some(Call::Team(13, 25.0))
            } else if self.mode() == Mode::CaptureTheFlag
                && target.is_some_and(|i| self.objectives.carries_flag(i))
            {
                Some(Call::Team(12, 10.0))
            } else if carrying
                && near_base
                && bot
                    .team
                    .zip(self.flag_icon_states())
                    .is_some_and(|(team, states)| states[team] != 0)
            {
                Some(Call::Team(1, 25.0))
            } else if near_base && target.is_some() {
                Some(Call::Team(14, 15.0))
            } else if target.is_some_and(|target| {
                self.fighters[0]
                    .last_hostile_impulse
                    .is_some_and(|(attacker, at)| {
                        target == attacker
                            && self.time - at < 2.0
                            && distance_squared(eye, self.fighters[target].walker.position)
                                < 800.0_f32.powi(2)
                    })
            }) {
                Some(Call::Team(10, 10.0))
            } else if escorting_player && target.is_none() {
                Some(Call::Team(3, 10.0))
            } else if near_base
                && bot.walker.speed() < 38.0
                && !carrying
                && self.objectives.flags_home()
            {
                Some(Call::Team(9, 45.0))
            } else {
                None
            };
            if let Some(call) = call {
                self.say(map, id, call);
            }
        }
    }
}
