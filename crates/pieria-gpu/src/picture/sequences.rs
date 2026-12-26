//! Which processing each picture of a stream gets, where one sequence's differs from the next's.

use std::collections::VecDeque;

use super::Process;

/// The most changes kept: far more than the pictures any decoder holds back (H.264 and H.265 at
/// most 16), so only a stream that changes with every picture could need one let go.
const MAX_CHANGES: usize = 64;

/// The processing of a stream's pictures as it changes with the stream's sequences and HDR
/// metadata, by the tags of the units they came from (`set_tag`). A decoder that puts pictures
/// out in another order than it decodes them still holds an old sequence's last pictures when
/// the next one's processing is given, and asks here for each picture's own as it comes out.
/// Tags must not fall from unit to unit, as they don't where units are counted.
#[derive(Debug, Clone, Default)]
pub struct Processes(VecDeque<(Option<u64>, Process)>);

impl Processes {
    /// Has the pictures of the units tagged `tag`, and of those after them, processed as
    /// `process` says; those of the units before keep theirs. Where units aren't tagged, it is
    /// for every picture still to come out.
    pub fn set(&mut self, tag: Option<u64>, process: Process) {
        match self.0.back_mut() {
            Some((_, last)) if *last == process => {}
            Some((from, last)) if *from == tag => *last = process,
            _ => {
                if self.0.len() == MAX_CHANGES {
                    self.0.pop_front();
                }
                self.0.push_back((tag, process));
            }
        }
    }

    /// The processing of a picture that came from units tagged `tag`: the last given for it, or
    /// the first kept for one from before all of them. None where none was given.
    pub fn of(&self, tag: Option<u64>) -> Option<Process> {
        let given = self.0.iter().rev().find(|(from, _)| *from <= tag);
        given.or(self.0.front()).map(|&(_, process)| process)
    }
}

#[cfg(test)]
mod tests;
