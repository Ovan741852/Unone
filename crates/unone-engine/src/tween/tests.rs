use super::ease::EASES;
use super::*;

fn track(keys: &[(f64, f64, Ease)]) -> Track {
    Track { keys: keys.iter().map(|&(at, value, ease)| Key { at, value, ease }).collect() }
}

#[test]
fn every_ease_starts_at_nothing_and_arrives() {
    for (name, ease) in EASES {
        assert_eq!(Ease::parse(name), Some(ease));
        let end = if ease == Ease::Arch { 0.0 } else { 1.0 };
        assert!(ease.at(0.0).abs() < 1e-9, "{name} starts at {}", ease.at(0.0));
        assert!((ease.at(1.0) - end).abs() < 1e-9, "{name} ends at {}", ease.at(1.0));
        assert_eq!(ease.at(-3.0), ease.at(0.0));
        assert_eq!(ease.at(7.0), ease.at(1.0));
        // No curve jumps, but for step.
        let mut last = ease.at(0.0);
        for i in 1..=1000 {
            let now = ease.at(f64::from(i) / 1000.0);
            assert!(ease == Ease::Step || (now - last).abs() < 0.02, "{name} jumps at {i}: {last} to {now}");
            last = now;
        }
    }
    assert_eq!(Ease::parse("ease_sideways"), None);
}

#[test]
fn eases_fx_also_has_draw_the_same_curve() {
    let shared = [(Ease::Linear, 0), (Ease::Smooth, 1), (Ease::In, 2), (Ease::Out, 3), (Ease::Back, 4), (Ease::Arch, 5), (Ease::Step, 6)];
    for (ease, fx) in shared {
        for i in 0..=50 {
            let t = f64::from(i) / 50.0;
            assert!((ease.at(t) - crate::fx::layout::ease(fx, t)).abs() < 1e-8, "{ease:?} at {t}");
        }
    }
}

#[test]
fn spring_and_back_pass_the_end_and_bounce_does_not() {
    let peak = |ease: Ease| (0..=1000).map(|i| ease.at(f64::from(i) / 1000.0)).fold(0.0, f64::max);
    let least = |ease: Ease| (0..=1000).map(|i| ease.at(f64::from(i) / 1000.0)).fold(1.0, f64::min);
    assert!(peak(Ease::Back) > 1.05);
    assert!(peak(Ease::Spring) > 1.05);
    assert!(peak(Ease::Bounce) <= 1.0);
    assert!(least(Ease::Anticipate) < -0.05);
    assert!((peak(Ease::Arch) - 1.0).abs() < 1e-9);
}

#[test]
fn a_track_holds_before_its_first_key_and_after_its_last() {
    let slide = track(&[(1.0, 10.0, Ease::Linear), (2.0, 20.0, Ease::Linear), (2.0, 50.0, Ease::Linear), (3.0, 0.0, Ease::Out)]);
    slide.check("slide").unwrap();
    assert_eq!(slide.at(0.0), 10.0);
    assert_eq!(slide.at(1.5), 15.0);
    assert_eq!(slide.at(2.0), 50.0, "two keys at one time are a jump");
    assert_eq!(slide.at(3.0), 0.0);
    assert_eq!(slide.at(9.0), 0.0);
    // An arch is over where it began.
    let hop = track(&[(0.0, 2.0, Ease::Linear), (1.0, 5.0, Ease::Arch)]);
    assert!((hop.at(0.5) - 5.0).abs() < 1e-9);
    assert!((hop.at(1.0) - 2.0).abs() < 1e-9);
    assert!((hop.at(4.0) - 2.0).abs() < 1e-9);
    // A later first key starts from where the thing is, unless it says its own.
    let late = track(&[(1.0, 8.0, Ease::Linear)]).starting_from(4.0);
    assert_eq!(late.at(0.5), 6.0);
    assert_eq!(track(&[(0.0, 8.0, Ease::Linear)]).starting_from(4.0).at(0.0), 8.0);
}

#[test]
fn bad_tracks_say_what_is_wrong() {
    for (bad, says) in [
        (track(&[]), "1 to 64 keys"),
        (track(&[(0.5, 0.0, Ease::Linear), (0.2, 1.0, Ease::Linear)]), "key times go up, but 0.2 comes after 0.5"),
        (track(&[(-1.0, 0.0, Ease::Linear)]), "seconds from 0 to 86400, not -1"),
        (track(&[(0.0, f64::NAN, Ease::Linear)]), "a finite number"),
    ] {
        let error = bad.check("values.x").unwrap_err();
        assert!(error.starts_with("TWEEN_INVALID: values.x") && error.contains(says), "{error}");
    }
}
