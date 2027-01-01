//! Built-in, deterministic teaching data. No example is ever associated with a real project.
use le_telemetry::*;

pub fn example() -> (Log, MapSnapshot) {
    let mut log = Log { name: "Twin pulls   /   Example session".into(), format: "Synthetic".into(), ..Default::default() };
    for (id, name, unit) in [
        ("rpm", "Engine speed", "rpm"),
        ("load", "Engine load", "%"),
        ("actual", "Manifold pressure", "kPa"),
        ("target", "Requested pressure", "kPa"),
        ("lambda", "Lambda", "λ"),
        ("temp", "Intake temperature", "°C"),
    ] {
        log.channels.push(Channel {
            source: "Simulator".into(),
            id: id.into(),
            name: name.into(),
            unit: unit.into(),
            rate_hz: Some(50.),
            ..Default::default()
        });
    }
    for i in 0..=1200 {
        let t = i as f64 / 50.;
        if (9.7..10.6).contains(&t) {
            continue;
        }
        let p = t % 12.;
        let ramp = (p / 9.).min(1.) * ((12. - p) / 3.).min(1.);
        let rpm = 1500. + ramp * 2400.;
        let load = 20. + (p / 3.).min(1.) * ((11. - p) / 3.).clamp(0., 1.) * (64. + 8. * (1.4 * p).sin() + if t >= 12. { 4. } else { 0. });
        let target = 100. + (load - 20.) * 1.5;
        let pressure = target + (if t >= 12. { 6. } else { 21. }) * (-((p - 6.) / 0.65).powi(2)).exp() + 2. * (p * 8.).sin()
            - 9. * (p * 1.5).sin() * (1. - p / 3.).max(0.);
        for (ch, value) in log.channels.iter_mut().zip([
            rpm,
            load,
            pressure,
            target,
            1. - ramp * 0.15 + 0.015 * (t * 6.).sin(),
            28. + t * 0.42 + 0.7 * (p * 0.5).sin(),
        ]) {
            ch.samples.push(numeric(t, value));
        }
    }
    log.marks = vec![Mark { t: 6., label: "Pressure peak".into() }, Mark { t: 18., label: "Second pull".into() }];
    log.gaps.push(Gap { start: 9.7, end: 10.6, reason: "Simulated signal loss".into() });
    let map = MapSnapshot {
        key: "example".into(),
        name: "Pressure reference · example".into(),
        unit: "kPa".into(),
        x: Axis {
            name: "Engine speed".into(),
            unit: "rpm".into(),
            values: vec![1500., 1800., 2100., 2400., 2700., 3000., 3300., 3600., 3900.],
        },
        y: Axis { name: "Engine load".into(), unit: "%".into(), values: vec![100., 90., 80., 70., 60., 50., 40., 30., 20.] },
        values: (0..9).flat_map(|r| std::iter::repeat_n(220. - 15. * r as f64, 9)).collect(),
        ..Default::default()
    };
    (log, map)
}
