//! Frame-format data: frame steps, data counts and the documented sampling rule.
//!
//! Source: `NNS_IntermediateFileFormat` §5.1.2 (Frame format, table 5-2 and Code 1,
//! `getLinearInterpValue`) and `G3D_BinaryFormat.pdf` tables 3-32..3-34, 3-42, 3-49
//! (`*_STEP_1/2/4`, `*_LAST_INTERP_MASK`). With frame step 2 or 4 the data holds every
//! n-th frame up to `iframe_last_interp = ((numFrame - 1) >> shift) << shift` and then
//! every remaining frame; culled frames are linearly interpolated from their neighbours.
#[allow(unused_imports)]
use crate::prelude::*;

use formatkit_core::{Error, Result};

/// One of the three frame steps (`*_STEP_1/2/4`, bits 31–30 of an info word).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FrameStep {
    One,
    Two,
    Four,
}

impl FrameStep {
    /// From the two-bit field (0, 1, 2); 3 is undefined.
    pub fn from_bits(bits: u32) -> Result<Self> {
        Ok(match bits {
            0 => Self::One,
            1 => Self::Two,
            2 => Self::Four,
            v => {
                return Err(Error::InvalidField {
                    what: "frame step",
                    value: v as u64,
                })
            }
        })
    }

    pub fn bits(self) -> u32 {
        match self {
            Self::One => 0,
            Self::Two => 1,
            Self::Four => 2,
        }
    }

    /// 1, 2 or 4.
    pub fn step(self) -> u32 {
        1 << self.shift()
    }

    /// 0, 1 or 2.
    pub fn shift(self) -> u32 {
        self.bits()
    }

    /// The `LAST_INTERP` value the converter writes for `num_frame` frames:
    /// `(numFrame - 1) & ~(step - 1)` for steps 2/4, `numFrame` for step 1.
    pub fn documented_last_interp(self, num_frame: u16) -> u32 {
        match self {
            Self::One => num_frame as u32,
            _ => (num_frame as u32).saturating_sub(1) & !(self.step() - 1),
        }
    }
}

/// Number of stored values for a frame-format track of `num_frame` frames.
///
/// Step 1 stores one value per frame. Steps 2/4 store frames `0, n, 2n, …` up to
/// `last_interp` and then each frame after it: frame `f >= last_interp` reads value
/// `(f >> shift) + (f - last_interp)` (Code 1), so the count is that index for the last
/// frame plus one.
pub fn data_count(step: FrameStep, last_interp: u32, num_frame: u16) -> Result<usize> {
    let nf = num_frame as u32;
    if nf == 0 {
        return Ok(0);
    }
    match step {
        FrameStep::One => Ok(nf as usize),
        _ => {
            if last_interp > nf - 1 {
                return Err(Error::InvalidField {
                    what: "LAST_INTERP beyond the last frame",
                    value: last_interp as u64,
                });
            }
            Ok((((nf - 1) >> step.shift()) + (nf - 1 - last_interp) + 1) as usize)
        }
    }
}

/// The value index and interpolation weight for integer frame `frame`:
/// `(index, weight1)` where the sample is `(v[index] * (step - w1) + v[index + 1] * w1)
/// >> shift`, or plain `v[index]` when `w1 == 0`.
pub fn locate(step: FrameStep, last_interp: u32, frame: u32) -> (usize, u32) {
    if step == FrameStep::One {
        return (frame as usize, 0);
    }
    let shift = step.shift();
    let ival = frame >> shift;
    if frame >= last_interp {
        return ((ival + (frame - last_interp)) as usize, 0);
    }
    (ival as usize, frame - (ival << shift))
}

/// Sample an integer (fixed-point) track at integer `frame` with the documented rule.
/// A single-value track is constant.
pub fn sample_i32(values: &[i32], step: FrameStep, last_interp: u32, frame: u32) -> i32 {
    if values.len() <= 1 {
        return values.first().copied().unwrap_or(0);
    }
    let (i, w1) = locate(step, last_interp, frame);
    let i = i.min(values.len() - 1);
    if w1 == 0 || i + 1 >= values.len() {
        return values[i];
    }
    let w0 = step.step() - w1;
    let v = values[i] as i64 * w0 as i64 + values[i + 1] as i64 * w1 as i64;
    (v >> step.shift()) as i32
}

/// The index of the value used at `frame` with no interpolation (nearest stored frame
/// at or before it), for index-valued tracks such as joint rotations.
pub fn index_pair(
    step: FrameStep,
    last_interp: u32,
    frame: u32,
    len: usize,
) -> (usize, usize, u32) {
    if len == 0 {
        return (0, 0, 0);
    }
    let (i, w1) = locate(step, last_interp, frame);
    let i = i.min(len - 1);
    if w1 == 0 || i + 1 >= len {
        (i, i, 0)
    } else {
        (i, i + 1, w1)
    }
}

/// `fx16`/`fx32` (12 fractional bits) to a float.
pub fn fx(v: i32) -> f64 {
    v as f64 / 4096.0
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::prelude::*;
    use super::*;

    #[test]
    fn counts_match_table_5_2() {
        // 16 frames: step 2 keeps 0,2,…,14,15 (9); step 4 keeps 0,4,8,12,13,14,15 (7).
        let l2 = FrameStep::Two.documented_last_interp(16);
        let l4 = FrameStep::Four.documented_last_interp(16);
        assert_eq!((l2, l4), (14, 12));
        assert_eq!(data_count(FrameStep::Two, l2, 16).unwrap(), 9);
        assert_eq!(data_count(FrameStep::Four, l4, 16).unwrap(), 7);
        assert_eq!(data_count(FrameStep::One, 16, 16).unwrap(), 16);
    }

    #[test]
    fn sampling_interpolates_culled_frames() {
        let v = [0, 400, 800, 1200, 1300, 1400, 1500];
        let l4 = 12;
        assert_eq!(sample_i32(&v, FrameStep::Four, l4, 0), 0);
        assert_eq!(sample_i32(&v, FrameStep::Four, l4, 2), 200);
        assert_eq!(sample_i32(&v, FrameStep::Four, l4, 12), 1200);
        assert_eq!(sample_i32(&v, FrameStep::Four, l4, 15), 1500);
    }
}
