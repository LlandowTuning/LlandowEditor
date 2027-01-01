//! Symbols for the vehicle, powertrain and owner in a project.
use super::{Canvas, icon};

pub(super) fn paint(c: &Canvas<'_>, symbol: char) -> bool {
    match symbol {
        icon::CAR => car(c),
        icon::ENGINE => engine(c),
        icon::CHIP => ecu(c),
        icon::PERSON => client(c),
        _ => return false,
    }
    true
}

fn car(c: &Canvas<'_>) {
    // The windscreen and bonnet share a single edge.
    c.line(&[(4.5, 10.), (6.3, 5.4), (7.7, 4.5), (16.3, 4.5), (17.7, 5.4), (19.5, 10.)]);
    if !c.tiny {
        c.line(&[(2.5, 8.7), (4.5, 10.)]);
        c.line(&[(21.5, 8.7), (19.5, 10.)]);
    }
    let body = [(4.5, 10.), (19.5, 10.), (21.5, 12.4), (21.5, 17.7), (2.5, 17.7), (2.5, 12.4)];
    c.area(&body);
    c.outline(&body);
    for x in [5., 15.5] {
        c.bar(x, 12.7, 3.5, 2., 1.);
    }
    if !c.tiny {
        c.bar(10., 13.8, 4., 1.6, 0.8);
    }
    c.bar(3.1, 17.7, 3.8, 3.2, 1.);
    c.bar(17.1, 17.7, 3.8, 3.2, 1.);
}

fn engine(c: &Canvas<'_>) {
    // Cylinder head, belt pulley and flared transmission housing.
    c.line(&[(8., 3.5), (15., 3.5)]);
    c.line(&[(11.5, 3.5), (11.5, 7.)]);
    c.line(&[(2.5, 10.), (2.5, 16.)]);
    c.line(&[(2.5, 13.), (6., 13.)]);
    c.area(&[(6., 9.5), (8.5, 7.), (16.5, 7.), (16.5, 19.5), (10., 19.5), (6., 15.5)]);
    c.outline(&[
        (6., 9.5),
        (8.5, 7.),
        (16.5, 7.),
        (16.5, 10.5),
        (19., 10.5),
        (21.5, 8.5),
        (21.5, 18.),
        (19., 16.),
        (16.5, 16.),
        (16.5, 19.5),
        (10., 19.5),
        (6., 15.5),
    ]);
}

fn ecu(c: &Canvas<'_>) {
    for pin in [8., 12., 16.] {
        c.line(&[(pin, 2.5), (pin, 5.5)]);
        c.line(&[(pin, 18.5), (pin, 21.5)]);
        c.line(&[(2.5, pin), (5.5, pin)]);
        c.line(&[(18.5, pin), (21.5, pin)]);
    }
    c.rect(5.5, 5.5, 13., 13., 2.);
    c.bar(9., 9., 6., 6., 1.);
}

fn client(c: &Canvas<'_>) {
    c.circle(12., 7., 4.2);
    let shoulders =
        [(3.5, 21.), (3.5, 19.), (4.2, 16.8), (6., 15.), (8.5, 14.2), (15.5, 14.2), (18., 15.), (19.8, 16.8), (20.5, 19.), (20.5, 21.)];
    c.area(&shoulders);
    c.outline(&shoulders);
}
