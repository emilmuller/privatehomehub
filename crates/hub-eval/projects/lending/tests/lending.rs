use lending::{Day, Shelf, fee};

#[test]
fn a_week_late() {
    assert_eq!(fee(Day::new(2026, 3, 2), Day::new(2026, 3, 9)), 1400);
}

#[test]
fn back_in_time() {
    assert_eq!(fee(Day::new(2026, 3, 9), Day::new(2026, 3, 2)), 0);
}

#[test]
fn over_a_leap_day() {
    assert_eq!(fee(Day::new(2028, 2, 28), Day::new(2028, 3, 1)), 400);
}

#[test]
fn only_one_can_have_it() {
    let mut shelf = Shelf::default();
    shelf.add(1, "The Moomins");
    shelf.lend(1, "Mrs. Berg", Day::new(2026, 5, 1)).unwrap();
    assert!(shelf.lend(1, "Leo", Day::new(2026, 5, 1)).is_err());
    assert_eq!(shelf.late(Day::new(2026, 5, 2)).count(), 1);
}
