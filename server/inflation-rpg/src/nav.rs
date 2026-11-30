//! 맵 1 길찾기: 걸은 방향·시간으로 칸 위치를 어림하고, 화면의 적정 LV로 바로잡는다.
//!
//! 칸 좌표는 (열, 행)이고 칸 가운데가 `.5`다. 새 판은 (4.5, 4.5)에서 시작한다.
//! 한 칸을 걷는 데 가로 약 575ms, 세로 550~750ms가 걸렸다(실제 기기에서 잰 값).

use std::{cmp::Reverse, collections::BinaryHeap, sync::Mutex};

use crate::game::Direction;

/// 맵 1 지역 배치(`inflation-rpg-maps`, 위 행부터).
const MAP1: [[u8; 9]; 9] = [
    [4, 5, 5, 5, 5, 5, 5, 5, 3],
    [4, 4, 5, 5, 5, 5, 5, 3, 3],
    [4, 4, 4, 5, 5, 5, 5, 3, 3],
    [4, 4, 4, 0, 0, 0, 3, 3, 3],
    [4, 4, 1, 0, 0, 0, 3, 3, 3],
    [4, 1, 1, 0, 0, 0, 1, 3, 3],
    [2, 1, 1, 1, 1, 1, 1, 3, 3],
    [2, 2, 2, 2, 2, 2, 2, 2, 2],
    [2, 2, 2, 2, 2, 2, 2, 2, 2],
];
/// 지역 번호별 적정 LV.
const ZONE_LEVEL: [u64; 6] = [1, 25, 72, 172, 300, 710];
pub const SPAWN: (f32, f32) = (4.5, 4.5);
/// 보스 0 위치: 맵 1 이미지 (800, 200) / 1600×1600 → 9×9 격자 (4.5, 1.125).
pub const BOSS0_CELL: (usize, usize) = (4, 1);
/// 맵 1 아래쪽 연못이 걸쳐 있어 피하는 편이 나은 칸들(실제 화면 확인).
const POND_CELLS: [(usize, usize); 2] = [(6, 6), (2, 6)];
/// 한 칸을 걷는 시간(ms).
pub const CELL_MS: f32 = 600.0;
/// 내 레벨보다 높은 지역을 지날 때 더하는 비용(칸 수). 적이 붙으면 지기 쉬워 돌아간다.
const DANGER_COST: u32 = 8;

/// 지금 칸 위치. 새 판에서 정해지고 `irpg_move`·`irpg_goto`로 걸을 때 바뀐다.
static POSITION: Mutex<Option<(f32, f32)>> = Mutex::new(None);

pub fn position() -> Option<(f32, f32)> {
    POSITION.lock().ok().and_then(|position| *position)
}

pub fn set_position(position: Option<(f32, f32)>) {
    if let Ok(mut slot) = POSITION.lock() {
        *slot = position;
    }
}

pub fn is_map1_level(level: u64) -> bool {
    ZONE_LEVEL.contains(&level)
}

fn level_at(cell: (usize, usize)) -> u64 {
    ZONE_LEVEL[usize::from(MAP1[cell.1][cell.0])]
}

fn cell_of((x, y): (f32, f32)) -> (usize, usize) {
    (x.clamp(0.0, 8.99) as usize, y.clamp(0.0, 8.99) as usize)
}

/// 걸은 만큼 옮긴 위치(지도 밖으로는 못 나간다).
pub fn walked((x, y): (f32, f32), direction: Direction, millis: u32) -> (f32, f32) {
    let cells = millis as f32 / CELL_MS;
    let (x, y) = match direction {
        Direction::Left => (x - cells, y),
        Direction::Right => (x + cells, y),
        Direction::Up => (x, y - cells),
        Direction::Down => (x, y + cells),
    };
    (x.clamp(0.05, 8.95), y.clamp(0.05, 8.95))
}

/// 화면의 적정 LV과 어림한 칸이 다르면 가장 가까운, 그 LV인 칸 가운데로 옮긴다.
/// 맵 1에 없는 LV이면 위치를 모르는 것이다.
pub fn corrected(position: (f32, f32), observed: u64) -> Option<(f32, f32)> {
    if !is_map1_level(observed) {
        return None;
    }
    if level_at(cell_of(position)) == observed {
        return Some(position);
    }
    let mut best: Option<((f32, f32), f32)> = None;
    for (row, cells) in MAP1.iter().enumerate() {
        for column in 0..cells.len() {
            if level_at((column, row)) != observed {
                continue;
            }
            // 칸 안에서 지금 위치에 가장 가까운 점(경계 바로 안쪽).
            let x = position.0.clamp(column as f32 + 0.1, column as f32 + 0.9);
            let y = position.1.clamp(row as f32 + 0.1, row as f32 + 0.9);
            let distance = (x - position.0).abs() + (y - position.1).abs();
            if best.is_none_or(|(_, d)| distance < d) {
                best = Some(((x, y), distance));
            }
        }
    }
    best.map(|(point, _)| point)
}

/// 위치를 모를 때: 지금 LV인 칸 중 시작점에 가장 가까운 칸 가운데로 어림한다.
pub fn guess(observed: u64) -> Option<(f32, f32)> {
    corrected(SPAWN, observed)
}

/// 지금 칸에서 목표 LV 지역까지의 칸 경로(지금 칸 제외). 높은 지역은 되도록 피한다.
pub fn route(from: (f32, f32), target: u64, my_level: u64) -> Option<Vec<(usize, usize)>> {
    route_where(
        from,
        |cell| level_at(cell) == target,
        my_level,
        Some(target),
    )
}

/// 지금 칸에서 특정 칸까지의 경로(지금 칸 제외). `ignore_danger`면 높은 지역 우회를 끈다.
pub fn route_to_cell(
    from: (f32, f32),
    target: (usize, usize),
    my_level: u64,
    ignore_danger: bool,
) -> Option<Vec<(usize, usize)>> {
    route_where(
        from,
        |cell| cell == target,
        if ignore_danger { u64::MAX } else { my_level },
        None,
    )
}

fn route_where(
    from: (f32, f32),
    goal: impl Fn((usize, usize)) -> bool,
    my_level: u64,
    target_level: Option<u64>,
) -> Option<Vec<(usize, usize)>> {
    let start = cell_of(from);
    let cost = |cell: (usize, usize)| {
        let mut c = 1u32;
        if POND_CELLS.contains(&cell) {
            c += 3;
        }
        if level_at(cell) > my_level.max(1) && target_level != Some(level_at(cell)) {
            c += DANGER_COST;
        }
        c
    };
    let mut best = [[u32::MAX; 9]; 9];
    let mut previous = [[None::<(usize, usize)>; 9]; 9];
    let mut queue = BinaryHeap::new();
    best[start.1][start.0] = 0;
    queue.push(Reverse((0, start)));
    while let Some(Reverse((spent, cell))) = queue.pop() {
        if spent > best[cell.1][cell.0] {
            continue;
        }
        if goal(cell) {
            let mut path = vec![cell];
            let mut at = cell;
            while let Some(before) = previous[at.1][at.0] {
                if before == start {
                    break;
                }
                path.push(before);
                at = before;
            }
            path.reverse();
            if cell == start {
                path.clear();
            }
            return Some(path);
        }
        let (x, y) = (cell.0 as i32, cell.1 as i32);
        for (nx, ny) in [(x, y + 1), (x + 1, y), (x, y - 1), (x - 1, y)] {
            if !(0..9).contains(&nx) || !(0..9).contains(&ny) {
                continue;
            }
            let next = (nx as usize, ny as usize);
            let total = spent + cost(next);
            if total < best[next.1][next.0] {
                best[next.1][next.0] = total;
                previous[next.1][next.0] = Some(cell);
                queue.push(Reverse((total, next)));
            }
        }
    }
    None
}

/// 지금 위치에서 칸 가운데까지 걷는 두 걸음(가로, 세로). 0에 가까운 걸음은 뺀다.
pub fn steps_to(from: (f32, f32), cell: (usize, usize)) -> Vec<(Direction, u32)> {
    let (tx, ty) = (cell.0 as f32 + 0.5, cell.1 as f32 + 0.5);
    let mut steps = Vec::new();
    let dx = tx - from.0;
    if dx.abs() > 0.15 {
        let direction = if dx > 0.0 {
            Direction::Right
        } else {
            Direction::Left
        };
        steps.push((direction, (dx.abs() * CELL_MS) as u32));
    }
    let dy = ty - from.1;
    if dy.abs() > 0.15 {
        let direction = if dy > 0.0 {
            Direction::Down
        } else {
            Direction::Up
        };
        steps.push((direction, (dy.abs() * CELL_MS) as u32));
    }
    steps
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spawn_is_level_1() {
        assert_eq!(level_at(cell_of(SPAWN)), 1);
    }

    #[test]
    fn routes_to_the_nearest_zone() {
        // 시작점 오른쪽 2칸이 172, 왼쪽(25를 지나) 300.
        let path = route(SPAWN, 172, 1).unwrap();
        assert_eq!(path.last().map(|&cell| level_at(cell)), Some(172));
        assert_eq!(path.len(), 2);
        let path = route(SPAWN, 300, 400).unwrap();
        assert_eq!(path.last().map(|&cell| level_at(cell)), Some(300));
        assert!(route(SPAWN, 1, 1).unwrap().is_empty());
        assert!(route(SPAWN, 999, 1).is_none());
    }

    #[test]
    fn avoids_dangerous_zones_on_the_way() {
        // Lv 30에서 72로 갈 때 300·710 지역을 지나지 않는다.
        let path = route(SPAWN, 72, 30).unwrap();
        assert!(path.iter().all(|&cell| level_at(cell) <= 72));
    }

    #[test]
    fn corrects_with_the_observed_level() {
        // 어림은 아직 0 지역인데 화면은 172: 가장 가까운 172 칸으로 옮긴다.
        let fixed = corrected((5.8, 4.5), 172).unwrap();
        assert_eq!(level_at(cell_of(fixed)), 172);
        assert!((fixed.0 - 6.1).abs() < 0.01);
        assert_eq!(corrected((4.5, 4.5), 1), Some((4.5, 4.5)));
        assert_eq!(corrected((4.5, 4.5), 90), None);
    }

    #[test]
    fn walking_moves_by_cells() {
        let (x, _) = walked(SPAWN, Direction::Right, 600);
        assert!((x - 5.5).abs() < 0.01);
        assert_eq!(steps_to(SPAWN, (6, 4)), vec![(Direction::Right, 1200)]);
    }

    #[test]
    fn routes_straight_to_boss0_and_avoids_pond() {
        let path = route_to_cell(SPAWN, BOSS0_CELL, 450, true).unwrap();
        assert_eq!(path, vec![(4, 3), (4, 2), (4, 1)]);
        // (5, 6)에서 172 지역으로 갈 때 연못 칸 (6, 6)을 피해 위로 돌아간다.
        let path = route((5.5, 6.5), 172, 100).unwrap();
        assert!(!path.contains(&(6, 6)), "path went through pond: {path:?}");
    }
}
