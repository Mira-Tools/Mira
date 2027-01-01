//! Lets one animation go over into the next, as Spine's `AnimationState` does on a single track.
//!
//! What both animations move goes from the one to the other. What only the old one moves goes back
//! to how the model was built, and what only the new one moves comes from there. Attachments and
//! the order of slots change at once.

use std::collections::{HashMap, HashSet};

use super::{
    data::{Animation, ConstraintField, Keys, Mix, Sample, SkeletonData, Timeline, single},
    skeleton::{Skeleton, wrap_degrees},
};

/// More animations than this are never mixed with each other, however fast they are chosen.
const LAYERS: usize = 4;

/// What a timeline moves. Two timelines with the same property replace each other.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Property {
    Attachment(usize),
    Color(usize),
    TwoColor(usize),
    Rotate(usize),
    Translate(usize),
    Scale(usize),
    Shear(usize),
    Deform(usize, usize),
    Constraint(usize, ConstraintField),
    Order,
}

impl Property {
    fn of(keys: &Keys) -> Self {
        match keys {
            Keys::Attachment { slot, .. } => Self::Attachment(*slot),
            Keys::Color { slot, .. } => Self::Color(*slot),
            Keys::TwoColor { slot, .. } => Self::TwoColor(*slot),
            Keys::Rotate { bone, .. } => Self::Rotate(*bone),
            Keys::Translate { bone, .. } => Self::Translate(*bone),
            Keys::Scale { bone, .. } => Self::Scale(*bone),
            Keys::Shear { bone, .. } => Self::Shear(*bone),
            Keys::Deform { slot, attachment, .. } => Self::Deform(*slot, *attachment),
            Keys::Constraint { constraint, field, .. } => Self::Constraint(*constraint, *field),
            Keys::Order(_) => Self::Order,
        }
    }
}

/// How a timeline of an animation that is left behind takes part.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Part {
    /// An older animation moves the same.
    Subsequent,
    /// Nothing before it moves the same, and nothing after it: it fades.
    First,
    /// The next animation moves the same and takes over from its full strength.
    Hold,
    /// The next one moves the same, a later one does not: it fades with that one.
    HoldMix(usize),
}

/// One animation on the track.
struct Layer {
    animation: usize,
    time: f64,
    is_loop: bool,
    /// How far it has come in of the time it takes.
    mixed: f64,
    duration: f64,
    /// How far the one before had come in when it was left.
    interrupted: f64,
    parts: Vec<Part>,
    /// For each timeline that turns a bone, how far it has turned on the way over and the last
    /// difference: the way around the circle must not change while mixing.
    turns: HashMap<usize, [f64; 2]>,
}

impl Layer {
    fn share(&self) -> f64 {
        if self.duration > 0. { (self.mixed / self.duration).min(1.) } else { 1. }
    }

    fn moment(&self, length: f64) -> f64 {
        if self.is_loop && length > 0. { self.time % length } else { self.time.min(length) }
    }
}

/// The animations that are mixed, the one that was chosen last at the end.
#[derive(Default)]
pub(super) struct Track {
    layers: Vec<Layer>,
}

impl Track {
    /// Goes over to an animation within `duration` seconds. `from` is what is shown now.
    pub fn change(&mut self, data: &SkeletonData, from: (usize, f64, bool), to: usize, duration: f64) {
        if duration <= 0. {
            return self.layers.clear();
        }
        let layer = |animation, time, is_loop| Layer {
            animation,
            time,
            is_loop,
            mixed: 0.,
            duration: 0.,
            interrupted: 1.,
            parts: Vec::new(),
            turns: HashMap::new(),
        };
        if self.layers.is_empty() {
            self.layers.push(layer(from.0, from.1, from.2));
        }
        if let Some(last) = self.layers.last_mut() {
            (last.time, last.is_loop) = (from.1, from.2);
        }
        let interrupted = self.layers.last().map_or(1., |last| if self.layers.len() > 1 { last.share() } else { 1. });
        for layer in &mut self.layers {
            layer.turns.clear();
        }
        self.layers.push(Layer { duration, interrupted, ..layer(to, 0., false) });
        if self.layers.len() > LAYERS {
            self.layers.remove(0);
        }
        self.divide(data);
    }

    pub fn clear(&mut self) {
        self.layers.clear();
    }

    pub fn is_mixing(&self) -> bool {
        self.layers.len() > 1
    }

    /// Lets time pass for everything but the place in the newest animation, which the player says.
    pub fn advance(&mut self, seconds: f64, data: &SkeletonData) {
        for layer in &mut self.layers {
            layer.time += seconds;
            layer.mixed += seconds;
        }
        // What is all in hides everything before it.
        if let Some(first) = self.layers.iter().rposition(|layer| layer.duration > 0. && layer.mixed >= layer.duration) {
            self.layers.drain(..first);
            if self.layers.len() < 2 {
                self.layers.clear();
            } else {
                (self.layers[0].duration, self.layers[0].mixed) = (0., 0.);
                self.divide(data);
            }
        }
    }

    /// Works out how the timelines of all layers take part.
    fn divide(&mut self, data: &SkeletonData) {
        let moved = |animation: usize| -> HashSet<Property> {
            data.animations[animation].timelines.iter().map(|timeline| Property::of(&timeline.keys)).collect()
        };
        let own: Vec<HashSet<Property>> = self.layers.iter().map(|layer| moved(layer.animation)).collect();
        let durations: Vec<f64> = self.layers.iter().map(|layer| layer.duration).collect();
        let mut seen = HashSet::new();
        for (at, layer) in self.layers.iter_mut().enumerate() {
            let part = |timeline: &Timeline| {
                let property = Property::of(&timeline.keys);
                if !seen.insert(property) {
                    return Part::Subsequent;
                }
                let at_once = matches!(property, Property::Attachment(_) | Property::Order);
                if at_once || !own.get(at + 1).is_some_and(|next| next.contains(&property)) {
                    return Part::First;
                }
                match (at + 2..own.len()).find(|later| !own[*later].contains(&property)) {
                    Some(later) if durations[at] > 0. => Part::HoldMix(later),
                    _ => Part::Hold,
                }
            };
            layer.parts = data.animations[layer.animation].timelines.iter().map(part).collect();
        }
    }
}

/// How strongly and onto what a timeline is applied.
struct Strength {
    alpha: f64,
    /// Starts from what is posed already, not from how the model was built.
    onto: bool,
    /// The animation is on its way out.
    leaving: bool,
}

impl Strength {
    fn mix(&self, setup: f64, current: f64, value: f64) -> f64 {
        let from = if self.onto { current } else { setup };
        single(from + (value - from) * self.alpha)
    }

    /// Scales keep the side they are on: a mirrored bone is not turned inside out on the way.
    fn scale(&self, setup: f64, current: f64, value: f64) -> f64 {
        let from = if self.onto { current } else { setup };
        let signed = |size: f64, of: f64| if of == 0. { 0. } else { size.abs().copysign(of) };
        let (from, value) = if self.leaving { (from, signed(value, from)) } else { (signed(from, value), value) };
        single(from + (value - from) * self.alpha)
    }
}

impl Skeleton {
    /// The skeleton while animations go over into each other. `time` is the place in the newest.
    pub(super) fn pose_track(&mut self, track: &mut Track, time: f64) {
        self.reset_pose();
        let data = self.data.clone();
        let count = track.layers.len();
        for at in 0..count {
            let next = track.layers.get(at + 1).map(|next| (next.share(), next.interrupted));
            let shares: [f64; LAYERS] = std::array::from_fn(|at| track.layers.get(at).map_or(1., Layer::share));
            let layer = &mut track.layers[at];
            let animation = &data.animations[layer.animation];
            let own = match next {
                Some(_) => single(layer.moment(animation.duration)),
                None => single(time),
            };
            let share = layer.share();
            for (index, timeline) in animation.timelines.iter().enumerate() {
                let part = layer.parts[index];
                let strength = match next {
                    None => Strength { alpha: share, onto: part == Part::Subsequent, leaving: false },
                    Some((next, interrupted)) => {
                        let alpha = match part {
                            Part::Subsequent | Part::First => interrupted * (1. - next),
                            Part::Hold => interrupted,
                            Part::HoldMix(later) => interrupted * (1. - shares[later]).max(0.),
                        };
                        Strength { alpha, onto: part == Part::Subsequent, leaving: true }
                    }
                };
                match (&timeline.keys, next.is_some()) {
                    // The order of slots cannot be half so.
                    (Keys::Order(_), true) => {}
                    (Keys::Order(_), false) => self.apply(&data, timeline, own),
                    // The old animation still says what is shown while its deformations are applied.
                    (Keys::Attachment { slot, names }, leaving) => {
                        self.slots[*slot].is_claimed = !leaving;
                        let shown = timeline.key_before(own).map_or(data.slots[*slot].attachment, |key| names[key]);
                        self.set_attachment(&data, *slot, shown);
                    }
                    _ => self.mix_in(&data, animation, index, own, &strength, &mut layer.turns),
                }
            }
        }
        // What only an old animation shows is gone.
        for (at, slot) in data.slots.iter().enumerate() {
            if !std::mem::take(&mut self.slots[at].is_claimed) {
                self.set_attachment(&data, at, slot.attachment);
            }
        }
        self.place_bones(&data);
    }

    fn mix_in(
        &mut self,
        data: &SkeletonData,
        animation: &Animation,
        index: usize,
        time: f64,
        strength: &Strength,
        turns: &mut HashMap<usize, [f64; 2]>,
    ) {
        let timeline = &animation.timelines[index];
        let sample = timeline.sample(time);
        // Before the first key the model is as it was built.
        let between = |values: [f64; 2], percent: f64| single(values[0] + single(single(values[1] - values[0]) * single(percent)));
        let value = |of: &dyn Fn(usize) -> f64, rest: f64| match sample {
            Some(Sample { from, to, percent }) => between([of(from), of(to)], percent),
            None => rest,
        };
        match &timeline.keys {
            Keys::Attachment { .. } | Keys::Order(_) => {}
            Keys::Rotate { bone, angles } => {
                let setup = data.bones[*bone].pose.rotation;
                let wanted = match sample {
                    Some(Sample { from, to, percent }) => {
                        let turn = single(wrap_degrees(single(angles[to] - angles[from])) * percent);
                        single(setup + single(wrap_degrees(single(angles[from] + turn))))
                    }
                    None => setup,
                };
                let pose = &mut self.bones[*bone].pose;
                let start = if strength.onto { pose.rotation } else { setup };
                if strength.alpha >= 1. {
                    pose.rotation = wanted;
                    return;
                }
                let difference = single(wrap_degrees(wanted - start));
                let known = turns.get(&index).copied();
                let total = if difference == 0. {
                    known.map_or(0., |known| known[0])
                } else {
                    let [mut last, before] = known.unwrap_or([0., difference]);
                    let mut positive = last >= 0.;
                    let sign = |value: f64| if value == 0. { 0. } else { value.signum() };
                    // It went through zero, not through the half turn.
                    if sign(before) != sign(difference) && before.abs() <= 90. {
                        if last.abs() > 180. {
                            last += 360. * sign(last);
                        }
                        positive = difference > 0.;
                    }
                    let mut total = difference + last - last % 360.;
                    if positive != (difference > 0.) {
                        total += 360. * sign(last);
                    }
                    total
                };
                turns.insert(index, [total, difference]);
                pose.rotation = single(wrap_degrees(start + total * strength.alpha));
            }
            Keys::Translate { bone, values } => {
                let (setup, pose) = (&data.bones[*bone].pose, &mut self.bones[*bone].pose);
                pose.x = strength.mix(setup.x, pose.x, setup.x + value(&|key| values[key][0], 0.));
                pose.y = strength.mix(setup.y, pose.y, setup.y + value(&|key| values[key][1], 0.));
            }
            Keys::Shear { bone, values } => {
                let (setup, pose) = (&data.bones[*bone].pose, &mut self.bones[*bone].pose);
                pose.shear_x = strength.mix(setup.shear_x, pose.shear_x, setup.shear_x + value(&|key| values[key][0], 0.));
                pose.shear_y = strength.mix(setup.shear_y, pose.shear_y, setup.shear_y + value(&|key| values[key][1], 0.));
            }
            Keys::Scale { bone, values } => {
                let (setup, pose) = (&data.bones[*bone].pose, &mut self.bones[*bone].pose);
                pose.scale_x = strength.scale(setup.scale_x, pose.scale_x, setup.scale_x * value(&|key| values[key][0], 1.));
                pose.scale_y = strength.scale(setup.scale_y, pose.scale_y, setup.scale_y * value(&|key| values[key][1], 1.));
            }
            Keys::Color { slot, colors } => {
                let (setup, own) = (data.slots[*slot].color, &mut self.slots[*slot]);
                own.color = std::array::from_fn(|at| {
                    strength.mix(setup[at], own.color[at], value(&|key| colors[key][at], setup[at])).clamp(0., 1.)
                });
            }
            Keys::TwoColor { slot, colors } => {
                let (setup, own) = (&data.slots[*slot], &mut self.slots[*slot]);
                own.color = std::array::from_fn(|at| {
                    strength.mix(setup.color[at], own.color[at], value(&|key| colors[key].0[at], setup.color[at])).clamp(0., 1.)
                });
                let (dark, current) = (setup.dark.unwrap_or_default(), own.dark.unwrap_or_default());
                own.dark = Some(std::array::from_fn(|at| {
                    strength.mix(dark[at], current[at], value(&|key| colors[key].1[at], dark[at])).clamp(0., 1.)
                }));
            }
            Keys::Deform { slot, attachment, length, vertices } => {
                let own = &mut self.slots[*slot];
                if own.attachment.and_then(|own| data.attachments[own].deform_of) != Some(*attachment) {
                    return;
                }
                let shape = &data.attachments[*attachment].vertices;
                // Around one bone the points themselves are kept, around several how far each moved.
                let rest = |at: usize| if shape.bones.is_none() { f64::from(shape.values[at]) } else { 0. };
                let onto = strength.onto && own.deformed;
                own.deform.resize(*length, 0.);
                for at in 0..*length {
                    let wanted = match sample {
                        Some(Sample { from, to, percent }) => {
                            let (a, b) = (f64::from(vertices[from * length + at]), f64::from(vertices[to * length + at]));
                            a + (b - a) * percent
                        }
                        None => rest(at),
                    };
                    let start = if onto { f64::from(own.deform[at]) } else { rest(at) };
                    own.deform[at] = (start + (wanted - start) * strength.alpha) as f32;
                }
                own.deformed = true;
            }
            Keys::Constraint { constraint, field, values } => {
                let (setup, own) = (&data.constraints[*constraint].setup, &mut self.constraints[*constraint].mix);
                let mixed = |of: fn(&Mix) -> f64, current: f64| {
                    strength.mix(of(setup), current, value(&|key| of(&values[key]), of(setup)))
                };
                match field {
                    ConstraintField::Ik => {
                        own.mix = mixed(|mix| mix.mix, own.mix);
                        own.softness = mixed(|mix| mix.softness, own.softness);
                        if !strength.leaving {
                            let key = sample.map_or(setup, |sample| &values[sample.from]);
                            (own.bend, own.compress, own.stretch) = (key.bend, key.compress, key.stretch);
                        }
                    }
                    ConstraintField::PathPosition => own.position = mixed(|mix| mix.position, own.position),
                    ConstraintField::PathSpacing => own.spacing = mixed(|mix| mix.spacing, own.spacing),
                    ConstraintField::PathMix => {
                        own.rotate = mixed(|mix| mix.rotate, own.rotate);
                        own.translate = mixed(|mix| mix.translate, own.translate);
                    }
                    ConstraintField::Transform => {
                        own.rotate = mixed(|mix| mix.rotate, own.rotate);
                        own.translate = mixed(|mix| mix.translate, own.translate);
                        own.scale = mixed(|mix| mix.scale, own.scale);
                        own.shear = mixed(|mix| mix.shear, own.shear);
                    }
                }
            }
        }
    }
}
