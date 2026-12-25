//! Where an MP4's frames are in its file, by its tables: which to start from for a time, and how much of it can be
//! played by the bytes of it that are here.

use std::{ops::Range, time::Duration};

/// The sample (from 1) being shown at ticks. runs: how many samples each last how long (stts).
pub(crate) fn sample_at(runs: impl Iterator<Item = (u32, u32)>, ticks: u64) -> u32 {
    let (mut sample, mut time) = (1u32, 0u64);
    for (count, each) in runs {
        let long = u64::from(count) * u64::from(each);
        if ticks < time + long {
            return sample + ((ticks - time) / u64::from(each.max(1))) as u32;
        }
        (sample, time) = (sample.saturating_add(count), time + long);
    }
    sample.saturating_sub(1).max(1)
}

/// When a sample (from 1) is read, in ticks. runs: stts, as sample_at's.
pub(crate) fn read_at(runs: impl Iterator<Item = (u32, u32)>, sample: u32) -> u64 {
    let (mut left, mut time) = (sample.saturating_sub(1), 0u64);
    for (count, each) in runs {
        let n = left.min(count);
        time += u64::from(n) * u64::from(each);
        left -= n;
    }
    time
}

/// What the table says of a sample (from 1). runs: of how many samples each says it (ctts).
pub(crate) fn said_of<T>(mut runs: impl Iterator<Item = (u32, T)>, sample: u32) -> Option<T> {
    let mut last = 0u32;
    runs.find_map(|(count, said)| {
        last = last.saturating_add(count);
        (sample <= last).then_some(said)
    })
}

/// When each chunk of samples is played, by where it is (chunks). runs: from which chunk (from 1) on they hold how
/// many samples (stsc); times: stts.
pub(crate) fn places(chunks: &[u64], runs: &[(u32, u32)], times: impl Iterator<Item = (u32, u32)>, timescale: u32) -> Vec<(u64, Duration)> {
    let (mut times, mut left, mut each) = (times, 0u32, 0u32);
    let (mut run, mut ticks) = (0, 0u64);
    chunks.iter().enumerate().map(|(i, place)| {
        while runs.get(run + 1).is_some_and(|(first, _)| *first as usize <= i + 1) {
            run += 1;
        }
        let at = Duration::from_secs_f64(ticks as f64 / f64::from(timescale.max(1)));
        let mut holds = runs.get(run).map_or(0, |(_, n)| *n);
        while holds > 0 {
            if left == 0 {
                let Some(next) = times.next() else { break };
                (left, each) = next;
                continue;
            }
            let n = holds.min(left);
            ticks += u64::from(n) * u64::from(each);
            (holds, left) = (holds - n, left - n);
        }
        (*place, at)
    }).collect()
}

/// What can be played, from when to when, by the bytes that are here (each stretch in order): each chunk whole.
pub(crate) fn played(places: &[(u64, Duration)], here: &[Range<u64>], length: Duration, size: u64) -> Vec<(Duration, Duration)> {
    here.iter().filter_map(|part| {
        let first = places.partition_point(|(place, _)| *place < part.start);
        // (the first chunk that isn't all here: the one that holds the end of what is)
        let end = if part.end >= size { places.len() } else { places.partition_point(|(place, _)| *place <= part.end).saturating_sub(1) };
        let from = places.get(first)?.1;
        (first < end).then(|| (from, places.get(end).map_or(length, |(_, at)| *at)))
    }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_time_is_found_by_the_tables_alone() {
        // (three samples of 10 ticks, then ones of 20)
        let runs = [(3, 10), (5, 20)];
        let at = |ticks| sample_at(runs.into_iter(), ticks);
        assert_eq!([0, 9, 10, 29, 30, 49, 50, 9999].map(at), [1, 1, 2, 3, 4, 4, 5, 8]);
        assert_eq!([1, 2, 4, 5, 8].map(|n| read_at(runs.into_iter(), n)), [0, 10, 30, 50, 110]);
        assert_eq!([1, 3, 4, 8, 9].map(|n| said_of(runs.into_iter(), n)), [Some(10), Some(10), Some(20), Some(20), None]);
    }

    #[test]
    fn what_is_here_is_said_in_time() {
        // (chunks of two samples, the last two of one; a second a sample)
        let places = places(&[100, 200, 300, 400], &[(1, 2), (3, 1)], [(6, 90)].into_iter(), 90);
        let seconds: Vec<u64> = places.iter().map(|(_, at)| at.as_secs()).collect();
        assert_eq!(seconds, [0, 2, 4, 5]);
        let played = |here: &[Range<u64>]| -> Vec<(u64, u64)> {
            super::played(&places, here, Duration::from_secs(6), 500).iter().map(|(a, b)| (a.as_secs(), b.as_secs())).collect()
        };
        assert_eq!(played(&[0..250]), [(0, 2)]);
        assert_eq!(played(&[0..200, 300..500]), [(0, 2), (4, 6)]);
        assert_eq!(played(&[0..50]), []);
        assert_eq!(played(&[0..500]), [(0, 6)]);
    }
}
