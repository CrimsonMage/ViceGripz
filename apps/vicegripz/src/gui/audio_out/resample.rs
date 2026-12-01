//! Fitting a sound to the output device: its channels mapped onto the
//! device's (a surround or four-channel sound folded down for stereo), and
//! its rate converted to the device's with four-point Hermite
//! interpolation. From 6StarWarrant's audio output.

/// Weight of the centre and surround channels folded into front left and
/// right (-3 dB).
const FOLD_WEIGHT: f32 = std::f32::consts::FRAC_1_SQRT_2;

/// Appends `input`'s frames of `from` channels to `out` as frames of `to`
/// channels. Channels are in WAVEFORMATEXTENSIBLE order: front left, front
/// right, centre, low frequency, back left, back right, side left, side
/// right.
pub fn map_channels(input: &[f32], from: usize, to: usize, out: &mut Vec<f32>) {
    if from == 0 || to == 0 {
        return;
    }
    for frame in input.chunks_exact(from) {
        match (from, to) {
            _ if from == to => out.extend_from_slice(frame),
            (_, 1) => out.push(frame.iter().take(2).sum::<f32>() / from.min(2) as f32),
            (1, _) => out.extend((0..to).map(|channel| if channel < 2 { frame[0] } else { 0.0 })),
            (4, 2) => out.extend_from_slice(&quad_to_stereo(frame)),
            (_, 2) => out.extend_from_slice(&fold_to_stereo(frame)),
            _ => out.extend((0..to).map(|channel| frame.get(channel).copied().unwrap_or(0.0))),
        }
    }
}

/// A surround frame folded to stereo: centre into both sides, back and
/// side channels into their side, the low-frequency channel dropped.
fn fold_to_stereo(frame: &[f32]) -> [f32; 2] {
    let channel = |index: usize| frame.get(index).copied().unwrap_or(0.0);
    let centre = channel(2) * FOLD_WEIGHT;
    let left = channel(0) + centre + (channel(4) + channel(6)) * FOLD_WEIGHT;
    let right = channel(1) + centre + (channel(5) + channel(7)) * FOLD_WEIGHT;
    [left.clamp(-1.0, 1.0), right.clamp(-1.0, 1.0)]
}

/// A four-channel frame (front left, front right, back left, back right)
/// folded to stereo.
fn quad_to_stereo(frame: &[f32]) -> [f32; 2] {
    let left = (frame[0] + frame[2]) * FOLD_WEIGHT;
    let right = (frame[1] + frame[3]) * FOLD_WEIGHT;
    [left.clamp(-1.0, 1.0), right.clamp(-1.0, 1.0)]
}

/// Converts a stream of frames from one rate to another.
pub struct Resampler {
    channels: usize,
    /// The last four source frames, oldest first; output falls between
    /// the second and the third.
    history: Vec<f32>,
    /// The next source frame, before it joins the history.
    incoming: Vec<f32>,
    /// Where between the second and third frames the next output falls.
    phase: f64,
    /// Source frames per output frame.
    step: f64,
}

impl Resampler {
    /// A resampler for frames of `channels` from `source_rate` to
    /// `output_rate`.
    pub fn new(channels: usize, source_rate: u32, output_rate: u32) -> Resampler {
        let step = f64::from(source_rate) / f64::from(output_rate.max(1));
        Resampler {
            channels,
            history: vec![0.0; 4 * channels],
            incoming: vec![0.0; channels],
            phase: 0.0,
            step,
        }
    }

    /// Fills `out` with output frames, taking source frames from `source`
    /// (which fills a frame and says whether it had one); the frames made
    /// before the source ran dry.
    pub fn process(
        &mut self,
        out: &mut [f32],
        mut source: impl FnMut(&mut [f32]) -> bool,
    ) -> usize {
        let channels = self.channels;
        let mut made = 0;
        for frame in out.chunks_exact_mut(channels) {
            while self.phase >= 1.0 {
                if !source(&mut self.incoming) {
                    return made;
                }
                self.history.copy_within(channels.., 0);
                self.history[3 * channels..].copy_from_slice(&self.incoming);
                self.phase -= 1.0;
            }
            for (channel, sample) in frame.iter_mut().enumerate() {
                let point = |index: usize| self.history[index * channels + channel];
                *sample = hermite(point(0), point(1), point(2), point(3), self.phase as f32);
            }
            self.phase += self.step;
            made += 1;
        }
        made
    }
}

/// Four-point Hermite interpolation between `y1` and `y2` at `t` in [0, 1).
fn hermite(y0: f32, y1: f32, y2: f32, y3: f32, t: f32) -> f32 {
    let c1 = 0.5 * (y2 - y0);
    let c2 = y0 - 2.5 * y1 + 2.0 * y2 - 0.5 * y3;
    let c3 = 0.5 * (y3 - y0) + 1.5 * (y1 - y2);
    ((c3 * t + c2) * t + c1) * t + y1
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn channels_map_up_down_and_fold() {
        let mut out = Vec::new();
        map_channels(&[0.5, -0.5], 1, 2, &mut out);
        assert_eq!(out, [0.5, 0.5, -0.5, -0.5]);
        out.clear();
        map_channels(&[0.2, 0.4], 2, 1, &mut out);
        assert!((out[0] - 0.3).abs() < 1e-6);
        out.clear();
        // 5.1: centre and back channels fold in, low frequency dropped.
        map_channels(&[0.1, 0.2, 0.3, 0.9, 0.4, 0.0], 6, 2, &mut out);
        assert!((out[0] - (0.1 + 0.3 * FOLD_WEIGHT + 0.4 * FOLD_WEIGHT)).abs() < 1e-6);
        assert!((out[1] - (0.2 + 0.3 * FOLD_WEIGHT)).abs() < 1e-6);
        out.clear();
        map_channels(&[0.1, 0.2], 2, 6, &mut out);
        assert_eq!(out, [0.1, 0.2, 0.0, 0.0, 0.0, 0.0]);
        out.clear();
        // Four channels: each back channel into its side.
        map_channels(&[0.1, 0.2, 0.3, 0.4], 4, 2, &mut out);
        assert!((out[0] - 0.4 * FOLD_WEIGHT).abs() < 1e-6);
        assert!((out[1] - 0.6 * FOLD_WEIGHT).abs() < 1e-6);
    }

    /// The source: a ramp of mono frames 0, 1, 2...
    fn ramp() -> impl FnMut(&mut [f32]) -> bool {
        let mut next = 0.0f32;
        move |frame: &mut [f32]| {
            frame[0] = next;
            next += 1.0;
            true
        }
    }

    #[test]
    fn equal_rates_pass_frames_through_after_the_history_fills() {
        let mut resampler = Resampler::new(1, 48_000, 48_000);
        let mut out = [0.0f32; 8];
        assert_eq!(resampler.process(&mut out, ramp()), 8);
        // Output lags the source by two frames (the interpolation's
        // history), and a ramp interpolates exactly.
        assert_eq!(out[3..], [0.0, 1.0, 2.0, 3.0, 4.0]);
    }

    #[test]
    fn a_higher_output_rate_interpolates_between_frames() {
        let mut resampler = Resampler::new(1, 48_000, 96_000);
        let mut out = [0.0f32; 16];
        resampler.process(&mut out, ramp());
        let steps: Vec<f32> = out[8..].windows(2).map(|pair| pair[1] - pair[0]).collect();
        assert!(
            steps.iter().all(|step| (step - 0.5).abs() < 1e-5),
            "{steps:?}"
        );
    }

    #[test]
    fn a_dry_source_stops_without_losing_its_place() {
        let mut resampler = Resampler::new(2, 44_100, 48_000);
        let mut given = 0;
        let mut out = [0.0f32; 20];
        let made = resampler.process(&mut out, |frame: &mut [f32]| {
            given += 1;
            frame.fill(1.0);
            given <= 3
        });
        assert!(made > 0 && made < 10);
        let more = resampler.process(&mut out, |frame: &mut [f32]| {
            frame.fill(1.0);
            true
        });
        assert_eq!(more, 10);
        assert!(
            (out[18] - 1.0).abs() < 1e-6,
            "steady once the history is full"
        );
    }
}
