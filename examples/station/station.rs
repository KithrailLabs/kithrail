//! A passenger can board a train alongside the shelter only while it
//! is at rest at this stop. Integer millimeters avoid rounding boundary
//! differences when this decision is reproduced on another node.
#[derive(Debug, PartialEq, Eq)]
pub enum Boarding {
    Waiting,
    Available,
    Full,
    AlreadyAboard,
}

#[derive(Debug)]
pub struct Stop {
    pub station: u32,
    pub train_at: Option<u32>,
    pub speed_mm_s: i32,
    pub doors_open: bool,
    pub vacancies: u16,
}

impl Stop {
    pub fn offer(&self, distance_mm: u32, aboard: bool) -> Boarding {
        if aboard {
            return Boarding::AlreadyAboard;
        }
        if self.train_at != Some(self.station)
            || self.speed_mm_s != 0
            || !self.doors_open
            || distance_mm > 1600
        {
            return Boarding::Waiting;
        }
        if self.vacancies == 0 {
            Boarding::Full
        } else {
            Boarding::Available
        }
    }
    pub fn board(&mut self, distance_mm: u32, aboard: &mut bool) -> bool {
        if self.offer(distance_mm, *aboard) != Boarding::Available {
            return false;
        }
        self.vacancies -= 1;
        *aboard = true;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn docked() -> Stop {
        Stop {
            station: 42,
            train_at: Some(42),
            speed_mm_s: 0,
            doors_open: true,
            vacancies: 1,
        }
    }
    #[test]
    fn invalid_arrival_does_not_consume_capacity() {
        let mut stop = docked();
        let mut aboard = false;
        for (at, speed, open, distance) in [
            (None, 0, true, 500),
            (Some(17), 0, true, 400),
            (Some(42), -1, true, 1000),
            (Some(42), 10, true, 600),
            (Some(42), 0, false, 1600),
            (Some(42), 0, true, 1601),
        ] {
            stop.train_at = at;
            stop.speed_mm_s = speed;
            stop.doors_open = open;
            assert!(!stop.board(distance, &mut aboard));
            assert_eq!(stop.vacancies, 1);
            assert!(!aboard);
        }
    }
    #[test]
    fn one_passenger_claims_the_last_place_once() {
        let mut stop = docked();
        let mut aboard = false;
        assert!(stop.board(1600, &mut aboard));
        assert!(aboard);
        assert_eq!(stop.offer(0, aboard), Boarding::AlreadyAboard);
        assert!(!stop.board(0, &mut aboard));
        assert_eq!(stop.offer(750, false), Boarding::Full);
        assert_eq!(stop.vacancies, 0);
    }
}
