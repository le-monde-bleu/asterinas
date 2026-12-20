// SPDX-License-Identifier: MPL-2.0

//! Both recipes use the same eight storage slots. The split recipe reserves
//! two for controls and serves the oldest control before reports.
pub(super) struct Queue<T, const RESERVED: bool> {
    jobs: [Option<(bool, T)>; 8],
    pub(super) len: usize,
    reports: usize,
}

impl<T, const RESERVED: bool> Queue<T, RESERVED> {
    pub(super) const fn new() -> Self {
        Self {
            jobs: [const { None }; 8],
            len: 0,
            reports: 0,
        }
    }
    pub(super) fn push(&mut self, control: bool, item: T) -> Result<(), T> {
        if self.len == 8 || (RESERVED && !control && self.reports == 6) {
            return Err(item);
        }
        self.jobs[self.len] = Some((control, item));
        self.len += 1;
        self.reports += usize::from(!control);
        Ok(())
    }

    pub(super) fn pop(&mut self) -> Option<T> {
        if self.len == 0 {
            return None;
        }
        let i = if RESERVED {
            self.jobs[..self.len]
                .iter()
                .position(|x| matches!(x, Some((true, _))))
                .unwrap_or(0)
        } else {
            0
        };
        let (control, item) = self.jobs[i].take().unwrap();
        self.jobs[i..self.len].rotate_left(1);
        self.len -= 1;
        self.reports -= usize::from(!control);
        Some(item)
    }
}

pub(super) fn valid(d: &[u8]) -> bool {
    d.len() == 12
        && d[..3] == [b'I', b'O', 2]
        && d[4..8] != [0; 4]
        && match d[3] {
            3 => d[8..].iter().all(|&v| v <= 100),
            4 => d[8..11] == [0; 3] && d[11] <= 1,
            _ => false,
        }
}
