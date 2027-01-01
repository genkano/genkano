use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::{Position, Rect};

/// Un contour qui ne dessine pas une pièce.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum OutlineError {
    /// Trop peu de coins, ou trop.
    #[error("le contour d'une pièce a de 3 à {max} coins", max = Outline::MAX_CORNERS)]
    Corners,
    /// Deux murs se touchent ailleurs qu'à leur coin commun.
    #[error("les murs d'une pièce se croisent")]
    Crossed,
}

/// Le contour d'une pièce : ses coins, dans l'ordre où les murs les relient.
///
/// Deux murs ne se touchent qu'à leur coin commun : l'intérieur est d'un seul tenant.
/// Tous les calculs sont faits en entiers, sans arrondi.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "Vec<Position>", into = "Vec<Position>")]
pub struct Outline(Vec<Position>);

/// Un point en demi-centimètres : le milieu de deux coins y est toujours entier.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Point {
    x: i128,
    y: i128,
}

impl From<Position> for Point {
    fn from(Position { x, y }: Position) -> Self {
        Self { x: i128::from(x) * 2, y: i128::from(y) * 2 }
    }
}

type Wall = (Point, Point);

/// La place d'un point par rapport à un contour.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Side {
    Inside,
    Border,
    Outside,
}

/// De quel côté de la droite `a`-`b` se trouve `c` : positif, négatif, ou nul dessus.
fn turn(a: Point, b: Point, c: Point) -> i128 {
    (b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x)
}

fn is_on((a, b): Wall, point: Point) -> bool {
    turn(a, b, point) == 0
        && (a.x.min(b.x)..=a.x.max(b.x)).contains(&point.x)
        && (a.y.min(b.y)..=a.y.max(b.y)).contains(&point.y)
}

/// Les deux murs se traversent, chacun entre ses deux bouts.
fn crosses((a, b): Wall, (c, d): Wall) -> bool {
    turn(a, b, c).signum() * turn(a, b, d).signum() < 0 && turn(c, d, a).signum() * turn(c, d, b).signum() < 0
}

fn touches(one: Wall, other: Wall) -> bool {
    crosses(one, other) || is_on(one, other.0) || is_on(one, other.1) || is_on(other, one.0) || is_on(other, one.1)
}

fn side(walls: &[Wall], point: Point) -> Side {
    let mut inside = false;
    for &(a, b) in walls {
        if is_on((a, b), point) {
            return Side::Border;
        }
        // Une demi-droite vers la droite traverse un nombre impair de murs depuis l'intérieur.
        if (a.y > point.y) != (b.y > point.y) && (turn(a, b, point) > 0) == (b.y > a.y) {
            inside = !inside;
        }
    }
    if inside { Side::Inside } else { Side::Outside }
}

/// Un morceau des murs de `own` est à l'intérieur de `other`, ou tous suivent ses murs.
/// Suppose qu'aucun mur n'en traverse un autre.
fn enters(own: &[Wall], other: &[Wall]) -> bool {
    let mut same = true;
    for &(a, b) in own {
        // Entre deux coins de l'autre contour, un mur reste d'un seul côté.
        let mut stops: Vec<Point> = other.iter().map(|wall| wall.0).filter(|&corner| is_on((a, b), corner)).collect();
        stops.extend([a, b]);
        stops.sort_by_key(|stop| (stop.x - a.x).abs() + (stop.y - a.y).abs());
        for pair in stops.windows(2) {
            let &[start, end] = pair else { continue };
            if start == end {
                continue;
            }
            match side(other, Point { x: (start.x + end.x) / 2, y: (start.y + end.y) / 2 }) {
                Side::Inside => return true,
                Side::Outside => same = false,
                Side::Border => {}
            }
        }
    }
    same
}

impl Outline {
    /// Le plus grand nombre de coins.
    pub const MAX_CORNERS: usize = 32;

    /// Les coins, dans l'ordre des murs.
    pub fn corners(&self) -> &[Position] {
        &self.0
    }

    fn walls(&self) -> Vec<Wall> {
        walls(&self.0)
    }

    /// Le plus petit rectangle qui contient la pièce.
    pub fn bounds(&self) -> Rect {
        let span = |value: fn(&Position) -> u32| {
            let values = self.0.iter().map(value);
            let start = values.clone().min().unwrap_or_default();
            (start, values.max().unwrap_or_default() - start)
        };
        let ((x, width), (y, length)) = (span(|corner| corner.x), span(|corner| corner.y));
        Rect { x, y, width, length }
    }

    /// Le double de la surface, en centimètres carrés : toujours un entier.
    pub fn double_surface(&self) -> u128 {
        let sum: i128 = self.walls().iter().map(|(a, b)| a.x * b.y - b.x * a.y).sum();
        // Les points sont en demi-centimètres.
        sum.unsigned_abs() / 4
    }

    /// Indique si le point est dans le contour, murs compris.
    pub fn contains(&self, point: Position) -> bool {
        side(&self.walls(), point.into()) != Side::Outside
    }

    /// Indique si deux contours partagent une surface. Un mur mitoyen n'en est pas une.
    pub fn overlaps(&self, other: &Self) -> bool {
        let (own, other) = (self.walls(), other.walls());
        own.iter().any(|&one| other.iter().any(|&two| crosses(one, two)))
            || enters(&own, &other)
            || enters(&other, &own)
    }
}

fn walls(corners: &[Position]) -> Vec<Wall> {
    let next = corners.iter().cycle().skip(1);
    corners.iter().zip(next).map(|(&a, &b)| (a.into(), b.into())).collect()
}

impl TryFrom<Vec<Position>> for Outline {
    type Error = OutlineError;

    fn try_from(corners: Vec<Position>) -> Result<Self, OutlineError> {
        if !(3..=Self::MAX_CORNERS).contains(&corners.len()) {
            return Err(OutlineError::Corners);
        }
        let walls = walls(&corners);
        for (index, &one) in walls.iter().enumerate() {
            for (other_index, &other) in walls.iter().enumerate().skip(index + 1) {
                let crossed = if other_index == index + 1 {
                    // Deux murs voisins partagent un coin, et rien d'autre.
                    is_on(one, other.1) || is_on(other, one.0)
                } else if index == 0 && other_index == walls.len() - 1 {
                    is_on(one, other.0) || is_on(other, one.1)
                } else {
                    touches(one, other)
                };
                if crossed {
                    return Err(OutlineError::Crossed);
                }
            }
        }
        Ok(Self(corners))
    }
}

impl From<Outline> for Vec<Position> {
    fn from(outline: Outline) -> Self {
        outline.0
    }
}

impl From<Rect> for Outline {
    /// Les quatre coins d'un rectangle, depuis le haut à gauche.
    fn from(Rect { x, y, width, length }: Rect) -> Self {
        let (right, bottom) = (x.saturating_add(width), y.saturating_add(length));
        Self([(x, y), (right, y), (right, bottom), (x, bottom)].map(|(x, y)| Position { x, y }).into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn outline(corners: &[(u32, u32)]) -> Result<Outline, OutlineError> {
        corners.iter().map(|&(x, y)| Position { x, y }).collect::<Vec<_>>().try_into()
    }

    /// Un L de 400 sur 400, sans son quart en haut à droite.
    const L: [(u32, u32); 6] = [(0, 0), (200, 0), (200, 200), (400, 200), (400, 400), (0, 400)];

    #[test]
    fn crossed_walls_are_refused() {
        assert_eq!(outline(&[(0, 0), (100, 0)]), Err(OutlineError::Corners));
        assert_eq!(outline(&[(0, 0); 33]), Err(OutlineError::Corners));
        for corners in [
            // Un sablier, un coin répété, un mur replié, un coin posé sur un autre mur.
            &[(0, 0), (100, 100), (100, 0), (0, 100)][..],
            &[(0, 0), (100, 0), (100, 0), (0, 100)],
            &[(0, 0), (100, 0), (50, 0), (50, 100)],
            &[(0, 0), (100, 0), (100, 100), (50, 0), (0, 100)],
            &[(0, 0), (100, 0), (200, 0)],
        ] {
            assert_eq!(outline(corners), Err(OutlineError::Crossed), "{corners:?}");
        }
        assert!(serde_json::from_str::<Outline>(r#"[{"x":0,"y":0},{"x":9,"y":0}]"#).is_err());
    }

    #[test]
    fn a_shape_is_measured() {
        let shape = outline(&L).unwrap();
        assert_eq!(shape.bounds(), Rect { x: 0, y: 0, width: 400, length: 400 });
        assert_eq!(shape.double_surface(), 2 * 120_000);
        let huge = outline(&[(0, 0), (u32::MAX, 0), (u32::MAX, u32::MAX)]).unwrap();
        assert!(huge.contains(Position { x: u32::MAX, y: 1 }));
    }

    #[test]
    fn points_are_inside_or_not() {
        let shape = outline(&L).unwrap();
        for (x, y, expected) in
            [(100, 100, true), (200, 100, true), (201, 100, false), (300, 200, true), (0, 401, false)]
        {
            assert_eq!(shape.contains(Position { x, y }), expected, "{x}, {y}");
        }
    }

    #[test]
    fn shapes_overlap_only_by_their_surface() {
        let shape = outline(&L).unwrap();
        let rect = |x, y, width, length| Outline::from(Rect { x, y, width, length });
        let cases = [
            (rect(200, 0, 200, 200), false),
            (rect(199, 0, 200, 200), true),
            (rect(400, 0, 100, 400), false),
            (rect(50, 250, 20, 20), true),
            (rect(0, 0, 400, 400), true),
            (shape.clone(), true),
            // Une croix : aucun coin dans l'autre.
            (outline(&[(50, 0), (100, 0), (100, 500), (50, 500)]).unwrap(), true),
            // Un triangle qui remplit le coin libre, puis un qui en sort.
            (outline(&[(200, 0), (400, 0), (400, 200)]).unwrap(), false),
            (outline(&[(200, 0), (400, 200), (199, 200)]).unwrap(), true),
        ];
        for (other, expected) in cases {
            assert_eq!(shape.overlaps(&other), expected, "{other:?}");
            assert_eq!(other.overlaps(&shape), expected, "{other:?}");
        }
    }

    #[test]
    fn the_direction_of_the_walls_does_not_matter() {
        let mut reversed = L;
        reversed.reverse();
        assert!(outline(&L).unwrap().overlaps(&outline(&reversed).unwrap()));
    }
}
