//! Numbers going from one type to another that holds a different range.
//!
//! `as` between integers keeps the low bits and drops the rest without a word: a row of
//! 4,294,967,297 becomes row 1. [`saturate`] answers with the nearest number the target type
//! has instead, which is the right answer for a row, a column, a count or a size on screen. Where a
//! number that does not fit means the input is broken (a length read from a file), use
//! `try_from` and say so.
//!
//! For a position moved by a change of length, [`signed_diff`] gives the change and
//! `usize::saturating_add_signed` applies it. [`step_round`] moves a choice in a list that wraps.

/// A number that can become a `T` by going to the nearest value `T` has. Call [`saturate`].
pub trait Saturate<T> {
    /// The nearest `T` to this number.
    fn to_nearest(self) -> T;
}

/// `number` as a `T`: itself when `T` has it, else the nearest value `T` has. A float loses its
/// fraction first (round it before for the nearest whole number); not-a-number becomes 0.
///
/// ```
/// use glint_platform::num::saturate;
///
/// assert_eq!(saturate::<u32>(7_usize), 7);
/// assert_eq!(saturate::<u32>(-1_i64), 0);
/// assert_eq!(saturate::<u8>(300.7_f32), 255);
/// ```
pub fn saturate<T>(number: impl Saturate<T>) -> T {
    number.to_nearest()
}

/// How much longer `new` is than `old`: negative when it is shorter.
pub fn signed_diff(new: usize, old: usize) -> isize {
    match new.checked_signed_diff(old) {
        Some(diff) => diff,
        None if new > old => isize::MAX,
        None => isize::MIN,
    }
}

/// The place `delta` steps from `at` in a list of `len` that goes round: one step past the last
/// is the first. `None` when the list is empty.
pub fn step_round(at: usize, delta: isize, len: usize) -> Option<usize> {
    let at = at.checked_rem(len)?;
    let steps = delta.unsigned_abs() % len;
    Some(if delta < 0 {
        (at + len - steps) % len
    } else {
        (at + steps) % len
    })
}

macro_rules! from_integers {
    ($($from:ty => $($to:ty)+;)+) => {$($(
        impl Saturate<$to> for $from {
            #[inline]
            fn to_nearest(self) -> $to {
                // A number that does not fit is above the range, unless it is negative.
                <$to>::try_from(self).unwrap_or_else(|_| {
                    if i128::try_from(self).is_ok_and(i128::is_negative) {
                        <$to>::MIN
                    } else {
                        <$to>::MAX
                    }
                })
            }
        }
    )+)+};
}

macro_rules! from_floats {
    ($($from:ty => $($to:ty)+;)+) => {$($(
        impl Saturate<$to> for $from {
            // `as` from a float to an integer is what this trait promises: it cuts the fraction
            // off, stops at the target's ends and makes not-a-number 0.
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            #[inline]
            fn to_nearest(self) -> $to {
                self as $to
            }
        }
    )+)+};
}

from_integers! {
    u16 => u8;
    i32 => u8 u16 u32 u64 usize;
    u32 => u8 u16 i32 usize isize;
    i64 => u8 u16 u32 i32 u64 usize isize;
    u64 => u8 u16 u32 i32 i64 usize isize;
    u128 => u8 u16 u32 i32 u64 i64 usize isize;
    isize => u8 u16 u32 i32 u64 i64 usize;
    usize => u8 u16 u32 i32 u64 i64 isize;
}

from_floats! {
    f32 => u8 u16 i16 u32 i32 u64 i64 usize isize;
    f64 => u8 u16 i16 u32 i32 u64 i64 usize isize;
}

#[cfg(test)]
mod tests {
    use super::{saturate, signed_diff, step_round};

    /// `as` wraps a number that does not fit round to a small or a negative one.
    #[test]
    fn saturate_stops_at_the_ends() {
        assert_eq!(saturate::<u32>(u64::from(u32::MAX)), u32::MAX);
        assert_eq!(saturate::<u32>(u64::from(u32::MAX) + 1), u32::MAX);
        assert_eq!(saturate::<i32>(-5_i64), -5);
        assert_eq!(saturate::<i32>(i64::MIN), i32::MIN);
        assert_eq!(saturate::<u16>(-1_i32), 0);
        assert_eq!(saturate::<i64>(u64::MAX), i64::MAX);
        assert_eq!(saturate::<u64>(u128::MAX), u64::MAX);
        assert_eq!(saturate::<u8>(254.9_f32), 254);
        assert_eq!(saturate::<u8>(-3.0_f32), 0);
        assert_eq!(saturate::<usize>(f32::INFINITY), usize::MAX);
        assert_eq!(saturate::<i16>(f64::NEG_INFINITY), i16::MIN);
        assert_eq!(saturate::<u32>(f64::NAN), 0);
    }

    #[test]
    fn a_difference_has_a_sign() {
        assert_eq!(signed_diff(7, 3), 4);
        assert_eq!(signed_diff(3, 7), -4);
        assert_eq!(signed_diff(usize::MAX, 0), isize::MAX);
        assert_eq!(signed_diff(0, usize::MAX), isize::MIN);
    }

    #[test]
    fn a_step_goes_round_both_ways() {
        assert_eq!(step_round(0, -1, 3), Some(2));
        assert_eq!(step_round(2, 1, 3), Some(0));
        assert_eq!(step_round(1, -7, 3), Some(0));
        assert_eq!(
            step_round(9, 1, 3),
            Some(1),
            "a choice past the end is brought in"
        );
        assert_eq!(step_round(0, 1, 0), None);
    }
}
