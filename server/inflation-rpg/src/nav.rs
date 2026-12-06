//! 다중 맵 길찾기(맵 1~77 및 보스 0~28).
//!
//! 위치는 `(맵 번호, u, v)`로 관리한다. `u, v ∈ [0.0, 1.0]`은 그 맵 안의 정규화 좌표다.
//! 걸은 방향·시간(1 월드 블록 = 400px ≈ 1350ms)으로 위치를 어림하고, 화면의 적정 LV로 바로잡는다.

use std::{
    cmp::Reverse,
    collections::{BinaryHeap, VecDeque},
    sync::Mutex,
};

use crate::game::Direction;

/// 1 월드 블록(400px)을 걷는 데 걸리는 시간(ms). 맵 1(4×4, 9×9 격자, 칸당 600ms) = 5400ms / 4.
pub const BLOCK_MS: f32 = 1350.0;
/// 내 레벨보다 높은 지역을 지날 때 더하는 비용(칸 수).
const DANGER_COST: u32 = 8;

/// 맵 안의 정규화 위치.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pos {
    pub map: u8,
    pub u: f32,
    pub v: f32,
}

pub const SPAWN: Pos = Pos {
    map: 1,
    u: 0.5,
    v: 0.5,
};

pub struct MapDef {
    pub id: u8,
    /// 월드 지도 블록 `(x, y, w, h)`. 1 블록 = 400px.
    pub world: (u8, u8, u8, u8),
    pub zones: &'static [u64],
    pub grid: &'static [&'static str],
    pub ponds: &'static [(usize, usize)],
}

/// 런타임에 내장 맵과 외부 규칙(`extra_maps`)을 통합해 쓰는 소유형 맵 정의.
#[derive(Debug, Clone)]
pub struct MapData {
    pub id: u8,
    pub world: (u8, u8, u8, u8),
    pub zones: Vec<u64>,
    pub grid: Vec<String>,
    pub ponds: Vec<(usize, usize)>,
}

impl From<&MapDef> for MapData {
    fn from(def: &MapDef) -> Self {
        Self {
            id: def.id,
            world: def.world,
            zones: def.zones.to_vec(),
            grid: def.grid.iter().map(|s| (*s).to_owned()).collect(),
            ponds: def.ponds.to_vec(),
        }
    }
}

impl From<&crate::rules::ExtraMapDef> for MapData {
    fn from(def: &crate::rules::ExtraMapDef) -> Self {
        Self {
            id: def.id,
            world: def.world,
            zones: def.zones.clone(),
            grid: def.grid.clone(),
            ponds: def.ponds.clone(),
        }
    }
}

impl MapData {
    pub fn rows(&self) -> usize {
        self.grid.len()
    }

    pub fn cols(&self) -> usize {
        self.grid[0].len()
    }

    pub fn has_level(&self, level: u64) -> bool {
        self.zones.contains(&level)
    }

    pub fn level_at(&self, (col, row): (usize, usize)) -> u64 {
        let byte = self.grid[row].as_bytes()[col];
        let zone = usize::from(byte - b'0');
        self.zones[zone]
    }

    pub fn cell_of(&self, u: f32, v: f32) -> (usize, usize) {
        let cols = self.cols();
        let rows = self.rows();
        let col = ((u * cols as f32).floor() as isize).clamp(0, cols as isize - 1) as usize;
        let row = ((v * rows as f32).floor() as isize).clamp(0, rows as isize - 1) as usize;
        (col, row)
    }

    pub fn cell_center(&self, (col, row): (usize, usize)) -> (f32, f32) {
        (
            (col as f32 + 0.5) / self.cols() as f32,
            (row as f32 + 0.5) / self.rows() as f32,
        )
    }

    pub fn ms_width(&self) -> f32 {
        f32::from(self.world.2) * BLOCK_MS
    }

    pub fn ms_height(&self) -> f32 {
        f32::from(self.world.3) * BLOCK_MS
    }
}

#[derive(Debug, Clone, Copy)]
pub struct BossDef {
    pub id: u32,
    pub map: u8,
    pub px: f32,
    pub py: f32,
    #[cfg_attr(not(test), allow(dead_code))]
    pub area_level: u64,
}

impl BossDef {
    pub fn pos(&self) -> Option<Pos> {
        let m = map(self.map)?;
        Some(Pos {
            map: self.map,
            u: (self.px / (f32::from(m.world.2) * 400.0)).clamp(0.02, 0.98),
            v: (self.py / (f32::from(m.world.3) * 400.0)).clamp(0.02, 0.98),
        })
    }
}

/// 인접 맵으로 넘어가는 문(공유 경계).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Neighbor {
    pub map: u8,
    pub direction: Direction,
    /// 현재 맵 경계의 문 위치 `(u, v)`.
    pub gate: (f32, f32),
    /// 넘어간 뒤 다음 맵 진입 위치 `(u, v)`.
    pub entry: (f32, f32),
}

pub const BOSSES: &[BossDef] = &[
    BossDef {
        id: 0,
        map: 1,
        px: 800.0,
        py: 200.0,
        area_level: 710,
    },
    BossDef {
        id: 1,
        map: 3,
        px: 1326.0,
        py: 1410.0,
        area_level: 2222,
    },
    BossDef {
        id: 2,
        map: 5,
        px: 818.0,
        py: 640.0,
        area_level: 2000,
    },
    BossDef {
        id: 3,
        map: 6,
        px: 816.0,
        py: 200.0,
        area_level: 5200,
    },
    BossDef {
        id: 4,
        map: 9,
        px: 440.0,
        py: 880.0,
        area_level: 10840,
    },
    BossDef {
        id: 5,
        map: 9,
        px: 1280.0,
        py: 1000.0,
        area_level: 12000,
    },
    BossDef {
        id: 6,
        map: 10,
        px: 790.0,
        py: 260.0,
        area_level: 12400,
    },
    BossDef {
        id: 7,
        map: 11,
        px: 150.0,
        py: 500.0,
        area_level: 13111,
    },
    BossDef {
        id: 8,
        map: 15,
        px: 835.0,
        py: 920.0,
        area_level: 20000,
    },
    BossDef {
        id: 9,
        map: 35,
        px: 400.0,
        py: 400.0,
        area_level: 25555,
    },
    BossDef {
        id: 10,
        map: 20,
        px: 550.0,
        py: 550.0,
        area_level: 27200,
    },
    BossDef {
        id: 11,
        map: 40,
        px: 250.0,
        py: 550.0,
        area_level: 27200,
    },
    BossDef {
        id: 12,
        map: 56,
        px: 400.0,
        py: 2060.0,
        area_level: 36000,
    },
    BossDef {
        id: 13,
        map: 57,
        px: 800.0,
        py: 900.0,
        area_level: 37777,
    },
    BossDef {
        id: 14,
        map: 58,
        px: 800.0,
        py: 1300.0,
        area_level: 41111,
    },
    BossDef {
        id: 15,
        map: 58,
        px: 1350.0,
        py: 760.0,
        area_level: 41111,
    },
    BossDef {
        id: 16,
        map: 58,
        px: 215.0,
        py: 850.0,
        area_level: 41111,
    },
    BossDef {
        id: 17,
        map: 58,
        px: 1180.0,
        py: 220.0,
        area_level: 41111,
    },
    BossDef {
        id: 18,
        map: 58,
        px: 355.0,
        py: 250.0,
        area_level: 41111,
    },
    BossDef {
        id: 19,
        map: 58,
        px: 800.0,
        py: 800.0,
        area_level: 41111,
    },
    BossDef {
        id: 20,
        map: 59,
        px: 430.0,
        py: 450.0,
        area_level: 20000,
    },
    BossDef {
        id: 21,
        map: 65,
        px: 540.0,
        py: 700.0,
        area_level: 58000,
    },
    BossDef {
        id: 22,
        map: 66,
        px: 200.0,
        py: 520.0,
        area_level: 50000,
    },
    BossDef {
        id: 23,
        map: 66,
        px: 550.0,
        py: 150.0,
        area_level: 67000,
    },
    BossDef {
        id: 24,
        map: 63,
        px: 150.0,
        py: 360.0,
        area_level: 75000,
    },
    BossDef {
        id: 25,
        map: 68,
        px: 570.0,
        py: 550.0,
        area_level: 93333,
    },
    BossDef {
        id: 26,
        map: 72,
        px: 270.0,
        py: 1600.0,
        area_level: 245000,
    },
    BossDef {
        id: 27,
        map: 72,
        px: 550.0,
        py: 1590.0,
        area_level: 250000,
    },
    BossDef {
        id: 28,
        map: 74,
        px: 800.0,
        py: 600.0,
        area_level: 450000,
    },
];

/// 맵 17~55(하늘 미로) 공통 지역 레벨 표.
const SKY_MAZE_ZONES: &[u64] = &[
    20100, 20800, 21500, 22600, 23700, 24200, 24900, 25555, 26000, 27200,
];

const MAP6_GRID: &[&str] = &[
    "6668998777",
    "6668998777",
    "6668998777",
    "6668888777",
    "6668888777",
    "6633554477",
    "6633554477",
    "1133554477",
    "1133554422",
    "1133004422",
    "1133000222",
    "1110000222",
    "1110000222",
    "1110000222",
    "1110000222",
];

pub const MAPS: &[MapDef] = &[
    MapDef {
        id: 1,
        world: (10, 10, 4, 4),
        zones: &[1, 25, 72, 172, 300, 710],
        grid: &[
            "455555553",
            "445555533",
            "444555533",
            "444000333",
            "441000333",
            "411000133",
            "211111133",
            "222222222",
            "222222222",
        ],
        ponds: &[(6, 6), (2, 6)],
    },
    MapDef {
        id: 2,
        world: (10, 14, 4, 4),
        zones: &[90, 132, 176, 192, 244, 315],
        grid: &[
            "111000000000",
            "111000000000",
            "111100000000",
            "111111100000",
            "111111110011",
            "333311111111",
            "333331111111",
            "333331122222",
            "333355222222",
            "333555222222",
            "335555222444",
            "555555444444",
            "555555444444",
            "555555444444",
        ],
        ponds: &[],
    },
    MapDef {
        id: 3,
        world: (14, 10, 4, 4),
        zones: &[220, 300, 380, 777, 1222, 1333, 2222],
        grid: &[
            "111133", "111133", "111545", "000454", "000545", "222454", "222266", "222266",
        ],
        ponds: &[],
    },
    MapDef {
        id: 4,
        world: (6, 10, 4, 4),
        zones: &[300, 470, 630, 810, 1000],
        grid: &[
            "4443331111",
            "4443311111",
            "4433311000",
            "4433312000",
            "4333322000",
            "3333222222",
            "3333222222",
        ],
        ponds: &[],
    },
    MapDef {
        id: 5,
        world: (10, 6, 4, 4),
        zones: &[750, 830, 950, 1200, 1350, 2000, 2300],
        grid: &[
            "333666444",
            "333666444",
            "333666444",
            "333555444",
            "333555444",
            "111000222",
            "111000222",
            "111000222",
            "111000222",
            "111000222",
        ],
        ponds: &[],
    },
    MapDef {
        id: 6,
        world: (10, 2, 4, 4),
        zones: &[2400, 2610, 2690, 2910, 3150, 3400, 4110, 4170, 5000, 5200],
        grid: MAP6_GRID,
        ponds: &[],
    },
    MapDef {
        id: 7,
        world: (10, 20, 4, 4),
        zones: &[7000, 6540, 6460, 5870, 5720, 5500, 5400, 5400, 5300, 5200],
        grid: MAP6_GRID,
        ponds: &[],
    },
    MapDef {
        id: 8,
        world: (10, 24, 4, 3),
        zones: &[7480, 7630, 8330, 8370, 8880, 9800, 10000],
        grid: &[
            "33330002222",
            "33330002222",
            "33330002222",
            "33311111222",
            "45411111444",
            "44411111454",
            "54445445444",
            "64544454456",
            "66666666666",
        ],
        ponds: &[],
    },
    MapDef {
        id: 9,
        world: (10, 27, 4, 3),
        zones: &[10100, 10430, 10670, 10750, 10840, 11111, 12000, 12222],
        grid: &[
            "0000011111",
            "0000011111",
            "2000011113",
            "2222013333",
            "2222773333",
            "2222773333",
            "4222773553",
            "4444775555",
            "4444475665",
            "4444475665",
            "4444475665",
        ],
        ponds: &[],
    },
    MapDef {
        id: 10,
        world: (14, 27, 3, 3),
        zones: &[10500, 11600, 12400, 13333],
        grid: &[
            "011122222",
            "011122222",
            "001122233",
            "001122333",
            "001122333",
            "001122233",
            "011122222",
            "011122222",
        ],
        ponds: &[],
    },
    MapDef {
        id: 11,
        world: (7, 27, 3, 3),
        zones: &[10800, 11800, 12600, 13111, 12900, 13666],
        grid: &[
            "11222222", "11122222", "11110022", "33110000", "33110000", "11110000", "11115555",
            "44445555", "44445555",
        ],
        ponds: &[],
    },
    MapDef {
        id: 12,
        world: (11, 30, 2, 3),
        zones: &[14700, 15800, 16900],
        grid: &["00", "11", "22"],
        ponds: &[],
    },
    MapDef {
        id: 13,
        world: (17, 21, 3, 3),
        zones: &[0],
        grid: &["00", "00"],
        ponds: &[],
    },
    MapDef {
        id: 14,
        world: (17, 24, 3, 3),
        zones: &[0],
        grid: &["00", "00"],
        ponds: &[],
    },
    MapDef {
        id: 15,
        world: (10, 33, 4, 3),
        zones: &[16700, 17500, 17500, 18400, 18400, 19300, 20000],
        grid: &[
            "111110000002222222",
            "111110000002222222",
            "111110000002222222",
            "111110000002222222",
            "111110000002222222",
            "111110000002222222",
            "111110000002244444",
            "111113300055544444",
            "111113355555544444",
            "333333355555544444",
            "333333366665555444",
            "333333366665555555",
            "333333366666555555",
            "333333366666555555",
            "333333366666555555",
            "333333366666555555",
            "333333366666555555",
            "333333366666555555",
            "333333366666555555",
            "333333366666555555",
        ],
        ponds: &[],
    },
    MapDef {
        id: 16,
        world: (11, 36, 2, 2),
        zones: &[20000],
        grid: &["00", "00"],
        ponds: &[],
    },
    // 하늘 미로 (맵 17~55)
    MapDef {
        id: 17,
        world: (13, 42, 2, 2),
        zones: SKY_MAZE_ZONES,
        grid: &["00", "11"],
        ponds: &[],
    },
    MapDef {
        id: 18,
        world: (17, 42, 2, 2),
        zones: SKY_MAZE_ZONES,
        grid: &["00", "11"],
        ponds: &[],
    },
    MapDef {
        id: 19,
        world: (11, 44, 2, 2),
        zones: SKY_MAZE_ZONES,
        grid: &["11", "32"],
        ponds: &[],
    },
    MapDef {
        id: 20,
        world: (13, 44, 2, 2),
        zones: SKY_MAZE_ZONES,
        grid: &["12", "39"],
        ponds: &[],
    },
    MapDef {
        id: 21,
        world: (15, 44, 2, 2),
        zones: SKY_MAZE_ZONES,
        grid: &["22", "82"],
        ponds: &[],
    },
    MapDef {
        id: 22,
        world: (17, 44, 2, 2),
        zones: SKY_MAZE_ZONES,
        grid: &["11", "21"],
        ponds: &[],
    },
    MapDef {
        id: 23,
        world: (11, 46, 2, 2),
        zones: SKY_MAZE_ZONES,
        grid: &["33", "33"],
        ponds: &[],
    },
    MapDef {
        id: 24,
        world: (13, 46, 2, 2),
        zones: SKY_MAZE_ZONES,
        grid: &["34", "54"],
        ponds: &[],
    },
    MapDef {
        id: 25,
        world: (15, 46, 2, 2),
        zones: SKY_MAZE_ZONES,
        grid: &["83", "77"],
        ponds: &[],
    },
    MapDef {
        id: 26,
        world: (17, 46, 2, 2),
        zones: SKY_MAZE_ZONES,
        grid: &["33", "73"],
        ponds: &[],
    },
    MapDef {
        id: 27,
        world: (19, 46, 2, 2),
        zones: SKY_MAZE_ZONES,
        grid: &["44", "35"],
        ponds: &[],
    },
    MapDef {
        id: 28,
        world: (11, 48, 2, 2),
        zones: SKY_MAZE_ZONES,
        grid: &["01", "06"],
        ponds: &[],
    },
    MapDef {
        id: 29,
        world: (13, 48, 2, 2),
        zones: SKY_MAZE_ZONES,
        grid: &["44", "55"],
        ponds: &[],
    },
    MapDef {
        id: 30,
        world: (15, 48, 2, 2),
        zones: SKY_MAZE_ZONES,
        grid: &["77", "76"],
        ponds: &[],
    },
    MapDef {
        id: 31,
        world: (17, 48, 2, 2),
        zones: SKY_MAZE_ZONES,
        grid: &["74", "76"],
        ponds: &[],
    },
    MapDef {
        id: 32,
        world: (19, 48, 2, 2),
        zones: SKY_MAZE_ZONES,
        grid: &["45", "55"],
        ponds: &[],
    },
    MapDef {
        id: 33,
        world: (11, 50, 2, 2),
        zones: SKY_MAZE_ZONES,
        grid: &["01", "11"],
        ponds: &[],
    },
    MapDef {
        id: 34,
        world: (13, 50, 2, 2),
        zones: SKY_MAZE_ZONES,
        grid: &["77", "77"],
        ponds: &[],
    },
    MapDef {
        id: 35,
        world: (15, 50, 2, 2),
        zones: SKY_MAZE_ZONES,
        grid: &["77", "77"],
        ponds: &[],
    },
    MapDef {
        id: 36,
        world: (17, 50, 2, 2),
        zones: SKY_MAZE_ZONES,
        grid: &["66", "66"],
        ponds: &[],
    },
    MapDef {
        id: 37,
        world: (19, 50, 2, 2),
        zones: SKY_MAZE_ZONES,
        grid: &["67", "67"],
        ponds: &[],
    },
    MapDef {
        id: 38,
        world: (21, 50, 2, 2),
        zones: SKY_MAZE_ZONES,
        grid: &["78", "78"],
        ponds: &[],
    },
    MapDef {
        id: 39,
        world: (23, 50, 2, 2),
        zones: SKY_MAZE_ZONES,
        grid: &["89", "89"],
        ponds: &[],
    },
    MapDef {
        id: 40,
        world: (25, 50, 2, 2),
        zones: SKY_MAZE_ZONES,
        grid: &["99", "99"],
        ponds: &[],
    },
    MapDef {
        id: 41,
        world: (11, 52, 2, 2),
        zones: SKY_MAZE_ZONES,
        grid: &["12", "22"],
        ponds: &[],
    },
    MapDef {
        id: 42,
        world: (13, 52, 2, 2),
        zones: SKY_MAZE_ZONES,
        grid: &["34", "34"],
        ponds: &[],
    },
    MapDef {
        id: 43,
        world: (15, 52, 2, 2),
        zones: SKY_MAZE_ZONES,
        grid: &["76", "61"],
        ponds: &[],
    },
    MapDef {
        id: 44,
        world: (17, 52, 2, 2),
        zones: SKY_MAZE_ZONES,
        grid: &["66", "01"],
        ponds: &[],
    },
    MapDef {
        id: 45,
        world: (19, 52, 2, 2),
        zones: SKY_MAZE_ZONES,
        grid: &["55", "15"],
        ponds: &[],
    },
    MapDef {
        id: 46,
        world: (21, 52, 2, 2),
        zones: SKY_MAZE_ZONES,
        grid: &["33", "33"],
        ponds: &[],
    },
    MapDef {
        id: 47,
        world: (11, 54, 2, 2),
        zones: SKY_MAZE_ZONES,
        grid: &["22", "22"],
        ponds: &[],
    },
    MapDef {
        id: 48,
        world: (13, 54, 2, 2),
        zones: SKY_MAZE_ZONES,
        grid: &["25", "33"],
        ponds: &[],
    },
    MapDef {
        id: 49,
        world: (15, 54, 2, 2),
        zones: SKY_MAZE_ZONES,
        grid: &["22", "22"],
        ponds: &[],
    },
    MapDef {
        id: 50,
        world: (17, 54, 2, 2),
        zones: SKY_MAZE_ZONES,
        grid: &["00", "01"],
        ponds: &[],
    },
    MapDef {
        id: 51,
        world: (19, 54, 2, 2),
        zones: SKY_MAZE_ZONES,
        grid: &["24", "22"],
        ponds: &[],
    },
    MapDef {
        id: 52,
        world: (21, 54, 2, 2),
        zones: SKY_MAZE_ZONES,
        grid: &["43", "23"],
        ponds: &[],
    },
    MapDef {
        id: 53,
        world: (15, 56, 2, 2),
        zones: SKY_MAZE_ZONES,
        grid: &["22", "22"],
        ponds: &[],
    },
    MapDef {
        id: 54,
        world: (17, 56, 2, 2),
        zones: SKY_MAZE_ZONES,
        grid: &["11", "11"],
        ponds: &[],
    },
    MapDef {
        id: 55,
        world: (19, 56, 2, 2),
        zones: SKY_MAZE_ZONES,
        grid: &["12", "12"],
        ponds: &[],
    },
    // 브릿지 / 보너스 스테이지 (맵 56~58)
    MapDef {
        id: 56,
        world: (5, 58, 2, 5),
        zones: &[28800, 30000, 33333, 34500, 36000],
        grid: &["00", "11", "22", "33", "44"],
        ponds: &[],
    },
    MapDef {
        id: 57,
        world: (10, 60, 4, 4),
        zones: &[37777, 37777, 37777, 37777, 37777, 37777, 37777],
        grid: &[
            "0123456", "5601234", "3456012", "4560123", "2345601", "6012345", "1234560",
        ],
        ponds: &[],
    },
    MapDef {
        id: 58,
        world: (14, 60, 4, 4),
        zones: &[41111],
        grid: &["00", "00"],
        ponds: &[],
    },
    MapDef {
        id: 59,
        world: (13, 36, 2, 2),
        zones: &[20000],
        grid: &["00", "00"],
        ponds: &[],
    },
    MapDef {
        id: 60,
        world: (4, 10, 2, 4),
        zones: &[20000],
        grid: &["00", "00"],
        ponds: &[],
    },
    // 사신 / 천공성 (맵 61~68)
    MapDef {
        id: 61,
        world: (15, 80, 3, 3),
        zones: &[43000, 44444, 45200, 47500],
        grid: &[
            "33333333333333",
            "33333333333333",
            "22333333333311",
            "22220000001111",
            "22220000001111",
            "22220000001111",
            "22220000001111",
            "22222200111111",
            "22222221111111",
            "22222221111111",
            "22222221111111",
        ],
        ponds: &[],
    },
    MapDef {
        id: 62,
        world: (15, 76, 3, 4),
        zones: &[47500, 54000, 63000, 70000],
        grid: &[
            "33", "33", "33", "33", "33", "22", "22", "22", "22", "22", "11", "11", "11", "11",
            "11", "00", "00", "00", "00", "00", "00",
        ],
        ponds: &[],
    },
    MapDef {
        id: 63,
        world: (12, 76, 3, 4),
        zones: &[54000, 58000, 75000],
        grid: &["22", "10"],
        ponds: &[],
    },
    MapDef {
        id: 64,
        world: (18, 76, 3, 4),
        zones: &[47500, 50000, 63000, 67000],
        grid: &[
            "3333333", "2222333", "2222333", "2222333", "0000333", "0000111", "0000111", "0000111",
        ],
        ponds: &[],
    },
    MapDef {
        id: 65,
        world: (9, 76, 3, 4),
        zones: &[58000, 75000],
        grid: &["0000001", "0000000"],
        ponds: &[],
    },
    MapDef {
        id: 66,
        world: (21, 76, 3, 4),
        zones: &[50000, 67000],
        grid: &["110", "000", "000", "000"],
        ponds: &[],
    },
    MapDef {
        id: 67,
        world: (15, 73, 3, 3),
        zones: &[70000, 79000],
        grid: &[
            "11111111", "11111111", "11111111", "11111111", "11111111", "11111111", "00111111",
            "00001111", "00000011", "00000001", "00000000", "00000000", "00000000", "00000000",
        ],
        ponds: &[],
    },
    MapDef {
        id: 68,
        world: (18, 73, 3, 3),
        zones: &[79000, 86000, 93333],
        grid: &[
            "0000000000000011111111",
            "0000000000000011111111",
            "0000000111111111111111",
            "0000001111111111111111",
            "0000001112222211111111",
            "0000222222222221111111",
            "0000222222222221111111",
            "0000222222222222111111",
            "0000222222222222111111",
            "0000222222222222111111",
            "0000022222222222111111",
            "0000022222222221111111",
            "0000002222221111111111",
            "0000000011111111111111",
            "0000000011111111111111",
            "0000000011111111111111",
            "0000000011111111111111",
        ],
        ponds: &[],
    },
    // 탑 / 상승 구간 (맵 69~72)
    MapDef {
        id: 69,
        world: (25, 75, 2, 8),
        zones: &[100000, 111111, 125000, 140000, 158000],
        grid: &[
            "44", "44", "44", "44", "33", "33", "33", "22", "22", "22", "11", "11", "11", "00",
            "00", "00", "00",
        ],
        ponds: &[],
    },
    MapDef {
        id: 70,
        world: (25, 67, 2, 8),
        zones: &[160000, 168000, 175000, 184000],
        grid: &["33", "22", "11", "00"],
        ponds: &[],
    },
    MapDef {
        id: 71,
        world: (25, 59, 2, 8),
        zones: &[184000, 190000, 198000, 200000, 210000, 214000, 222000],
        grid: &["56", "54", "34", "32", "12", "12", "00", "00"],
        ponds: &[],
    },
    MapDef {
        id: 72,
        world: (25, 52, 2, 7),
        zones: &[222000, 234000, 237000, 245000, 250000],
        grid: &[
            "34", "34", "34", "34", "34", "34", "34", "34", "34", "34", "34", "34", "34", "34",
            "34", "34", "34", "34", "31", "21", "21", "21", "21", "21", "21", "20", "20", "20",
            "20", "20", "20",
        ],
        ponds: &[],
    },
    // 최종 영역 (맵 73~77)
    MapDef {
        id: 73,
        world: (12, 106, 4, 4),
        zones: &[256000, 266666, 277777],
        grid: &[
            "2222222", "2222111", "0000111", "0000000", "0000000", "0000000", "0000000", "0000000",
            "0000000", "0000000", "0000000", "0000000", "0000000",
        ],
        ponds: &[],
    },
    MapDef {
        id: 74,
        world: (12, 102, 4, 4),
        zones: &[290000, 333333, 450000],
        grid: &[
            "111111121111111",
            "111111121111111",
            "111111121111111",
            "111111121111111",
            "011111121111110",
            "011111222111110",
            "001111222111100",
            "001111222111100",
            "000111222111000",
            "000011111110000",
            "000001111100000",
            "000000000000000",
            "000000000000000",
            "000000000000000",
            "000000000000000",
            "000000000000000",
            "000000000000000",
            "000000000000000",
        ],
        ponds: &[],
    },
    MapDef {
        id: 75,
        world: (8, 102, 4, 4),
        zones: &[300000],
        grid: &["0000", "0000", "0000", "0000"],
        ponds: &[],
    },
    MapDef {
        id: 76,
        world: (16, 102, 4, 4),
        zones: &[305000],
        grid: &["0000", "0000", "0000", "0000"],
        ponds: &[],
    },
    MapDef {
        id: 77,
        world: (12, 98, 4, 4),
        zones: &[340000, 360000],
        grid: &[
            "000000000000000000000",
            "000000000000000000000",
            "000000000000000000000",
            "000000000000000000000",
            "000000001111000000000",
            "000000001111000000000",
            "000000000000000000000",
            "000000000000000000000",
            "000000000000000000000",
            "000000000000000000000",
            "000000000000000000000",
        ],
        ponds: &[],
    },
];

static POSITION: Mutex<Option<Pos>> = Mutex::new(None);

pub fn position() -> Option<Pos> {
    POSITION.lock().ok().and_then(|pos| *pos)
}

pub fn set_position(pos: Option<Pos>) {
    if let Ok(mut slot) = POSITION.lock() {
        *slot = pos;
    }
}

fn all_maps() -> Vec<MapData> {
    let rules = crate::rules::current();
    let mut maps: Vec<MapData> = MAPS.iter().map(MapData::from).collect();
    for extra in &rules.extra_maps {
        let data = MapData::from(extra);
        if let Some(slot) = maps.iter_mut().find(|m| m.id == data.id) {
            *slot = data;
        } else {
            maps.push(data);
        }
    }
    maps
}

pub fn map(id: u8) -> Option<MapData> {
    let rules = crate::rules::current();
    if let Some(extra) = rules.extra_maps.iter().find(|m| m.id == id) {
        return Some(MapData::from(extra));
    }
    MAPS.iter().find(|m| m.id == id).map(MapData::from)
}

pub fn boss(id: u32) -> Option<BossDef> {
    let rules = crate::rules::current();
    if let Some(extra) = rules.extra_bosses.iter().find(|b| b.id == id) {
        return Some(BossDef {
            id: extra.id,
            map: extra.map,
            px: extra.px,
            py: extra.py,
            area_level: extra.area_level,
        });
    }
    BOSSES.iter().find(|b| b.id == id).copied()
}

pub fn is_warping_boss(boss_id: u32) -> bool {
    matches!(boss_id, 3 | 8 | 9 | 12 | 13 | 19 | 25 | 90)
        || crate::rules::current()
            .extra_warping_bosses
            .contains(&boss_id)
}

/// 워프 보스 격파 후 이동하는 목적지 맵 후보 목록.
pub fn warp_destinations(boss_id: u32) -> &'static [u8] {
    match boss_id {
        3 => &[7],
        8 => &[17, 18, 28, 50],
        9 => &[56],
        12 => &[57],
        13 | 19 => &[61],
        25 => &[69],
        90 => &[58],
        _ => &[],
    }
}

/// 워프 보스 격파 뒤 관측된 적정 LV로 워프 목적지 맵 위치를 우선 맞춘다.
pub fn sync_after_warp(boss_id: u32, observed: u64) -> Option<Pos> {
    for &dest_id in warp_destinations(boss_id) {
        if let Some(dest) = map(dest_id)
            && dest.has_level(observed)
        {
            let anchor = Pos {
                map: dest_id,
                u: 0.5,
                v: 0.5,
            };
            return corrected_in_map(anchor, observed).or(Some(anchor));
        }
    }
    sync_position(None, observed)
}

/// 월드 좌표가 우연히 맞닿아 있지만 실제 통로가 없는 맵 쌍을 차단한다.
fn is_blocked_border(a: u8, b: u8) -> bool {
    matches!((a, b), (40, 72) | (72, 40))
}

fn is_unused_map(m: &MapData) -> bool {
    m.zones.iter().all(|&z| z == 0)
}

pub fn is_known_level(level: u64) -> bool {
    all_maps().iter().any(|m| m.has_level(level))
}

/// 월드 좌표가 맞닿아 있는 인접 맵과 문 위치.
pub fn neighbors(map_id: u8) -> Vec<Neighbor> {
    let maps = all_maps();
    let Some(a) = maps.iter().find(|m| m.id == map_id) else {
        return Vec::new();
    };
    if is_unused_map(a) {
        return Vec::new();
    }
    let (ax, ay, aw, ah) = a.world;
    let mut out = Vec::new();
    for b in &maps {
        if b.id == a.id || is_unused_map(b) || is_blocked_border(a.id, b.id) {
            continue;
        }
        let (bx, by, bw, bh) = b.world;
        // 오른쪽 맞닿음
        if ax + aw == bx {
            let y0 = ay.max(by);
            let y1 = (ay + ah).min(by + bh);
            if y0 < y1 {
                let ym = (f32::from(y0) + f32::from(y1)) / 2.0;
                out.push(Neighbor {
                    map: b.id,
                    direction: Direction::Right,
                    gate: (0.98, (ym - f32::from(ay)) / f32::from(ah)),
                    entry: (0.06, (ym - f32::from(by)) / f32::from(bh)),
                });
            }
        }
        // 왼쪽 맞닿음
        if bx + bw == ax {
            let y0 = ay.max(by);
            let y1 = (ay + ah).min(by + bh);
            if y0 < y1 {
                let ym = (f32::from(y0) + f32::from(y1)) / 2.0;
                out.push(Neighbor {
                    map: b.id,
                    direction: Direction::Left,
                    gate: (0.02, (ym - f32::from(ay)) / f32::from(ah)),
                    entry: (0.94, (ym - f32::from(by)) / f32::from(bh)),
                });
            }
        }
        // 아래쪽 맞닿음
        if ay + ah == by {
            let x0 = ax.max(bx);
            let x1 = (ax + aw).min(bx + bw);
            if x0 < x1 {
                let xm = (f32::from(x0) + f32::from(x1)) / 2.0;
                out.push(Neighbor {
                    map: b.id,
                    direction: Direction::Down,
                    gate: ((xm - f32::from(ax)) / f32::from(aw), 0.98),
                    entry: ((xm - f32::from(bx)) / f32::from(bw), 0.06),
                });
            }
        }
        // 위쪽 맞닿음
        if by + bh == ay {
            let x0 = ax.max(bx);
            let x1 = (ax + aw).min(bx + bw);
            if x0 < x1 {
                let xm = (f32::from(x0) + f32::from(x1)) / 2.0;
                out.push(Neighbor {
                    map: b.id,
                    direction: Direction::Up,
                    gate: ((xm - f32::from(ax)) / f32::from(aw), 0.02),
                    entry: ((xm - f32::from(bx)) / f32::from(bw), 0.94),
                });
            }
        }
    }
    out
}

/// 걸은 만큼 정규화 위치를 옮긴다. `crossed`가 인접 맵으로 넘어가는 방향이면 경계 밖으로 나갔을 때 다음 맵으로 넘긴다.
pub fn walked(pos: Pos, direction: Direction, millis: u32) -> Pos {
    let Some(m) = map(pos.map) else {
        return pos;
    };
    let du = millis as f32 / m.ms_width();
    let dv = millis as f32 / m.ms_height();
    let (u, v) = match direction {
        Direction::Left => (pos.u - du, pos.v),
        Direction::Right => (pos.u + du, pos.v),
        Direction::Up => (pos.u, pos.v - dv),
        Direction::Down => (pos.u, pos.v + dv),
    };
    // 경계의 문 근처에서 바깥으로 걸어 나갔을 때만 인접 맵으로 넘어간 것으로 본다.
    // 문에서 떨어진 벽(예: v=0.24에서 왼쪽 벽)을 밀었을 때 잘못 맵 전환하지 않는다.
    let edge_hit = (direction == Direction::Left && u < 0.0)
        || (direction == Direction::Right && u > 1.0)
        || (direction == Direction::Up && v < 0.0)
        || (direction == Direction::Down && v > 1.0);
    if edge_hit
        && let Some(nb) = neighbors(pos.map).into_iter().find(|nb| {
            nb.direction == direction
                && match direction {
                    Direction::Left | Direction::Right => (pos.v - nb.gate.1).abs() <= 0.18,
                    Direction::Up | Direction::Down => (pos.u - nb.gate.0).abs() <= 0.18,
                }
        })
    {
        return Pos {
            map: nb.map,
            u: nb.entry.0,
            v: nb.entry.1,
        };
    }
    Pos {
        map: pos.map,
        u: u.clamp(0.01, 0.99),
        v: v.clamp(0.01, 0.99),
    }
}

/// 같은 맵 안에서 화면 적정 LV과 어림 칸이 다르면 가장 가까운 해당 LV 칸 경계 안쪽으로 옮긴다.
pub fn corrected_in_map(pos: Pos, observed: u64) -> Option<Pos> {
    let m = map(pos.map)?;
    if !m.has_level(observed) {
        return None;
    }
    if m.level_at(m.cell_of(pos.u, pos.v)) == observed {
        return Some(pos);
    }
    let cols = m.cols() as f32;
    let rows = m.rows() as f32;
    let mut best: Option<(Pos, f32)> = None;
    for row in 0..m.rows() {
        for col in 0..m.cols() {
            if m.level_at((col, row)) != observed {
                continue;
            }
            let u = pos
                .u
                .clamp((col as f32 + 0.1) / cols, (col as f32 + 0.9) / cols);
            let v = pos
                .v
                .clamp((row as f32 + 0.1) / rows, (row as f32 + 0.9) / rows);
            let dist = (u - pos.u).abs() + (v - pos.v).abs();
            if best.is_none_or(|(_, d)| dist < d) {
                best = Some((Pos { map: pos.map, u, v }, dist));
            }
        }
    }
    best.map(|(p, _)| p)
}

/// 화면 적정 LV로 현재 위치와 맵을 맞춘다(인접 맵 전환·워프 포함).
pub fn sync_position(current: Option<Pos>, observed: u64) -> Option<Pos> {
    if let Some(pos) = current {
        if let Some(fixed) = corrected_in_map(pos, observed) {
            return Some(fixed);
        }
        // 인접 맵 중 이 적정 LV가 있는 맵으로 넘어갔는지 확인한다(여러 개면 문이 가장 가까운 쪽 우선).
        let mut best_nb: Option<(Pos, f32)> = None;
        for nb in neighbors(pos.map) {
            if let Some(next_map) = map(nb.map)
                && next_map.has_level(observed)
            {
                let dist = (pos.u - nb.gate.0).abs() + (pos.v - nb.gate.1).abs();
                let entered = Pos {
                    map: nb.map,
                    u: nb.entry.0,
                    v: nb.entry.1,
                };
                let fixed = corrected_in_map(entered, observed).unwrap_or(entered);
                if best_nb.is_none_or(|(_, d)| dist < d) {
                    best_nb = Some((fixed, dist));
                }
            }
        }
        if let Some((fixed, _)) = best_nb {
            return Some(fixed);
        }
    }
    // 위치를 모르거나 워프했을 때: 맵 1에 있으면 맵 1 우선, 아니면 유일하게 일치하는 맵.
    let maps = all_maps();
    let matches: Vec<&MapData> = maps.iter().filter(|m| m.has_level(observed)).collect();
    let chosen = matches
        .iter()
        .find(|m| m.id == 1)
        .or_else(|| matches.first())?;
    let anchor = Pos {
        map: chosen.id,
        u: 0.5,
        v: 0.5,
    };
    corrected_in_map(anchor, observed)
}

/// 맵 그래프에서 `from_map` → `to_map` 최단 경로의 첫 인접 문.
pub fn map_path_next(from_map: u8, to_map: u8) -> Option<Neighbor> {
    if from_map == to_map {
        return None;
    }
    let mut visited = vec![from_map];
    let mut queue: VecDeque<(u8, Option<Neighbor>)> = VecDeque::new();
    queue.push_back((from_map, None));
    while let Some((cur, first_step)) = queue.pop_front() {
        for nb in neighbors(cur) {
            let step = first_step.unwrap_or(nb);
            if nb.map == to_map {
                return Some(step);
            }
            if !visited.contains(&nb.map) {
                visited.push(nb.map);
                queue.push_back((nb.map, Some(step)));
            }
        }
    }
    None
}

/// `area_level`이 있는 맵 중 `from_map`에서 가장 가까운(맵 이동 수가 적은) 맵을 고른다.
pub fn nearest_map_with_level(from_map: u8, area_level: u64) -> Option<u8> {
    if map(from_map).is_some_and(|m| m.has_level(area_level)) {
        return Some(from_map);
    }
    let mut visited = vec![from_map];
    let mut queue = VecDeque::new();
    queue.push_back(from_map);
    while let Some(cur) = queue.pop_front() {
        for nb in neighbors(cur) {
            if visited.contains(&nb.map) {
                continue;
            }
            if map(nb.map).is_some_and(|m| m.has_level(area_level)) {
                return Some(nb.map);
            }
            visited.push(nb.map);
            queue.push_back(nb.map);
        }
    }
    all_maps()
        .into_iter()
        .find(|m| m.has_level(area_level))
        .map(|m| m.id)
}

/// 같은 맵 안에서 목표 LV 지역까지의 칸 경로(지금 칸 제외).
pub fn route_in_map(pos: Pos, target_level: u64, my_level: u64) -> Option<Vec<(usize, usize)>> {
    let m = map(pos.map)?;
    route_where(
        &m,
        m.cell_of(pos.u, pos.v),
        |cell| m.level_at(cell) == target_level,
        my_level,
        Some(target_level),
    )
}

/// 같은 맵 안에서 목표 칸까지의 칸 경로(지금 칸 제외).
pub fn route_to_cell(
    pos: Pos,
    target: (usize, usize),
    my_level: u64,
    ignore_danger: bool,
) -> Option<Vec<(usize, usize)>> {
    let m = map(pos.map)?;
    route_where(
        &m,
        m.cell_of(pos.u, pos.v),
        |cell| cell == target,
        if ignore_danger { u64::MAX } else { my_level },
        None,
    )
}

fn route_where(
    m: &MapData,
    start: (usize, usize),
    goal: impl Fn((usize, usize)) -> bool,
    my_level: u64,
    target_level: Option<u64>,
) -> Option<Vec<(usize, usize)>> {
    let cols = m.cols();
    let rows = m.rows();
    let cost = |cell: (usize, usize)| {
        let mut c = 1u32;
        if m.ponds.contains(&cell) {
            c += 3;
        }
        let lv = m.level_at(cell);
        if lv > my_level.max(1) && target_level != Some(lv) {
            c += DANGER_COST;
        } else if target_level == Some(lv) {
            // 목표 지역 안에서도 고레벨 위험 구역에 바짝 붙은 좁은 경계 칸(예: 맵1 (6,5))은 피한다.
            let (x, y) = (cell.0 as i32, cell.1 as i32);
            let touches_danger = [(x - 1, y), (x + 1, y), (x, y - 1), (x, y + 1)]
                .into_iter()
                .any(|(nx, ny)| {
                    (0..cols as i32).contains(&nx)
                        && (0..rows as i32).contains(&ny)
                        && m.level_at((nx as usize, ny as usize)) > my_level.max(1).max(lv)
                });
            if touches_danger {
                c += 2;
            }
        }
        c
    };
    let mut best = vec![vec![u32::MAX; cols]; rows];
    let mut previous = vec![vec![None::<(usize, usize)>; cols]; rows];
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
            if !(0..cols as i32).contains(&nx) || !(0..rows as i32).contains(&ny) {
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

/// 지금 위치에서 같은 맵의 `(tu, tv)`까지 걷는 걸음(가로, 세로).
pub fn steps_to_uv(pos: Pos, (tu, tv): (f32, f32)) -> Vec<(Direction, u32)> {
    let Some(m) = map(pos.map) else {
        return Vec::new();
    };
    let mut steps = Vec::new();
    let du = tu - pos.u;
    let ms_x = (du.abs() * m.ms_width()) as u32;
    if ms_x >= 90 {
        let dir = if du > 0.0 {
            Direction::Right
        } else {
            Direction::Left
        };
        steps.push((dir, ms_x));
    }
    let dv = tv - pos.v;
    let ms_y = (dv.abs() * m.ms_height()) as u32;
    if ms_y >= 90 {
        let dir = if dv > 0.0 {
            Direction::Down
        } else {
            Direction::Up
        };
        steps.push((dir, ms_y));
    }
    steps
}

pub fn steps_to_cell(pos: Pos, cell: (usize, usize)) -> Vec<(Direction, u32)> {
    let Some(m) = map(pos.map) else {
        return Vec::new();
    };
    steps_to_uv(pos, m.cell_center(cell))
}

/// 제자리 왕복 전투에서 첫 걸음(`sweep[1]`)이 옆 고레벨/다른 지역으로 넘어가지 않도록
/// 안전한 방향이 `sweep[1]`에 오게 순서를 고른다.
pub fn safe_sweep(pos: Pos, home: u64, sweep: [Direction; 2], step_ms: u32) -> [Direction; 2] {
    let score = |dir: Direction| -> i32 {
        let next = walked(pos, dir, step_ms);
        if next.map != pos.map {
            return -20;
        }
        let Some(m) = map(next.map) else {
            return 0;
        };
        let lv = m.level_at(m.cell_of(next.u, next.v));
        if lv == home {
            10
        } else if lv > home {
            -30
        } else {
            -10
        }
    };
    if score(sweep[0]) > score(sweep[1]) {
        [sweep[1], sweep[0]]
    } else {
        sweep
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spawn_is_map1_level_1() {
        let m = map(1).unwrap();
        assert_eq!(m.level_at(m.cell_of(SPAWN.u, SPAWN.v)), 1);
    }

    #[test]
    fn map_graph_connects_early_and_mid_maps() {
        assert_eq!(map_path_next(1, 3).unwrap().direction, Direction::Right);
        assert_eq!(map_path_next(1, 4).unwrap().direction, Direction::Left);
        assert_eq!(map_path_next(1, 5).unwrap().direction, Direction::Up);
        assert_eq!(map_path_next(1, 2).unwrap().direction, Direction::Down);
        assert_eq!(map_path_next(1, 6).unwrap().map, 5);
        assert_eq!(map_path_next(7, 15).unwrap().map, 8);
        assert_eq!(nearest_map_with_level(1, 470), Some(4));
        assert_eq!(nearest_map_with_level(1, 777), Some(3));
        assert_eq!(nearest_map_with_level(1, 2300), Some(5));
        assert_eq!(nearest_map_with_level(1, 5200), Some(6));
    }

    #[test]
    fn routes_and_avoids_danger_and_ponds() {
        let path = route_in_map(SPAWN, 72, 30).unwrap();
        let m = map(1).unwrap();
        assert!(path.iter().all(|&cell| m.level_at(cell) <= 72));
        // (5, 6)에서 172로 갈 때 연못 (6, 6)을 피한다.
        let p = Pos {
            map: 1,
            u: 5.5 / 9.0,
            v: 6.5 / 9.0,
        };
        let path = route_in_map(p, 172, 100).unwrap();
        assert!(!path.contains(&(6, 6)), "path went through pond: {path:?}");
    }

    #[test]
    fn syncs_across_map_borders_and_boss_positions() {
        // 맵 1 오른쪽 끝에서 220이 보이면 맵 3으로 전환.
        let edge = Pos {
            map: 1,
            u: 0.95,
            v: 0.5,
        };
        let synced = sync_position(Some(edge), 220).unwrap();
        assert_eq!(synced.map, 3);
        // 맵 1 왼쪽 끝에서 왼쪽으로 걸으면(문 v=0.5 근처) 맵 4로 넘어간다.
        let left_edge = Pos {
            map: 1,
            u: 0.02,
            v: 0.5,
        };
        let crossed = walked(left_edge, Direction::Left, 450);
        assert_eq!(crossed.map, 4);
        assert!(crossed.u > 0.85);
        // 문에서 떨어진 벽(v=0.2)에서 왼쪽으로 걸으면 맵 1에 남는다.
        let wall_hit = walked(
            Pos {
                map: 1,
                u: 0.02,
                v: 0.2,
            },
            Direction::Left,
            450,
        );
        assert_eq!(wall_hit.map, 1);
        // 보스 0~3 좌표가 해당 지역 안에 들어간다.
        for id in 0..=3 {
            let b = boss(id).unwrap();
            let bp = b.pos().unwrap();
            let bm = map(b.map).unwrap();
            assert_eq!(bm.level_at(bm.cell_of(bp.u, bp.v)), b.area_level);
        }
    }

    #[test]
    fn safe_sweep_avoids_stepping_into_higher_zone() {
        // 맵 1 LV 1 오른쪽 끝(바로 오른쪽이 LV 172)에서는 Left가 먼저 와야 한다.
        let right_edge = Pos {
            map: 1,
            u: 5.85 / 9.0,
            v: 4.5 / 9.0,
        };
        let ordered = safe_sweep(right_edge, 1, [Direction::Left, Direction::Right], 250);
        assert_eq!(ordered[1], Direction::Left);
    }

    #[test]
    fn all_77_maps_and_29_bosses_are_valid() {
        for id in 1..=77u8 {
            let m = map(id).unwrap_or_else(|| panic!("missing map {id}"));
            assert!(!m.grid.is_empty(), "map {id} has empty grid");
            let cols = m.cols();
            assert!(cols > 0, "map {id} has 0 cols");
            for (r, row) in m.grid.iter().enumerate() {
                assert_eq!(row.len(), cols, "map {id} row {r} non-rectangular");
                for (c, b) in row.bytes().enumerate() {
                    assert!(b.is_ascii_digit(), "map {id} ({c},{r}) invalid byte {b:?}");
                    let idx = usize::from(b - b'0');
                    assert!(
                        idx < m.zones.len(),
                        "map {id} ({c},{r}) zone {idx} >= {}",
                        m.zones.len()
                    );
                }
            }
        }
        for id in 0..=28u32 {
            let b = boss(id).unwrap_or_else(|| panic!("missing boss {id}"));
            let bp = b.pos().unwrap_or_else(|| panic!("boss {id} missing pos"));
            assert!((0.02..=0.98).contains(&bp.u), "boss {id} u out of range");
            assert!((0.02..=0.98).contains(&bp.v), "boss {id} v out of range");
            let bm = map(b.map).unwrap();
            assert_eq!(
                bm.level_at(bm.cell_of(bp.u, bp.v)),
                b.area_level,
                "boss {id} (map {}) area_level mismatch at ({}, {})",
                b.map,
                bp.u,
                bp.v
            );
        }
    }

    #[test]
    fn late_game_clusters_connect_and_block_false_borders() {
        // 하늘 미로: 시작 후보(17, 18, 28, 50) → 보스 9(35), 10(20), 11(40)
        for start in [17u8, 18, 28, 50] {
            for target in [20u8, 35, 40] {
                assert!(
                    map_path_next(start, target).is_some(),
                    "sky maze missing path {start} -> {target}"
                );
            }
        }
        // 맵 40과 맵 72는 월드 좌표가 맞닿지만 통로가 없다.
        assert!(map_path_next(40, 72).is_none());
        assert!(map_path_next(72, 40).is_none());
        // 미사용 맵 13·14는 이웃이 없다.
        assert!(neighbors(13).is_empty());
        assert!(neighbors(14).is_empty());
        // 브릿지 / 보너스 스테이지: 맵 57 ↔ 58
        assert_eq!(map_path_next(57, 58).unwrap().map, 58);
        assert_eq!(map_path_next(58, 57).unwrap().map, 57);
        // 사신 / 천공성: 맵 61 → 보스 21(65), 22·23(66), 24(63), 25(68)
        for target in [63u8, 65, 66, 68] {
            assert!(
                map_path_next(61, target).is_some(),
                "four gods missing path 61 -> {target}"
            );
        }
        // 탑: 맵 69 → 70 → 71 → 72 (보스 26·27)
        assert_eq!(map_path_next(69, 72).unwrap().map, 70);
        assert_eq!(map_path_next(70, 72).unwrap().map, 71);
        assert_eq!(map_path_next(71, 72).unwrap().map, 72);
        // 최종 영역: 맵 73 → 74 (보스 28), 75, 76, 77
        for target in [74u8, 75, 76, 77] {
            assert!(
                map_path_next(73, target).is_some(),
                "final realm missing path 73 -> {target}"
            );
        }
    }

    #[test]
    fn warping_bosses_sync_to_expected_destination_maps() {
        for id in [3u32, 8, 9, 12, 13, 19, 25, 90] {
            assert!(is_warping_boss(id), "boss {id} should be warping");
            assert!(
                !warp_destinations(id).is_empty(),
                "boss {id} missing warp destinations"
            );
        }
        // 보스 3 격파 후 LV 5200이 보여도 맵 6이 아닌 워프 목적지 맵 7로 동기화해야 한다.
        assert_eq!(sync_after_warp(3, 5200).unwrap().map, 7);
        // 보스 8 격파 후 하늘 미로(17/18/28/50 중 하나)로 동기화.
        let sky = sync_after_warp(8, 20100).unwrap();
        assert!([17, 18, 28, 50].contains(&sky.map));
        assert_eq!(sync_after_warp(9, 28800).unwrap().map, 56);
        assert_eq!(sync_after_warp(12, 37777).unwrap().map, 57);
        assert_eq!(sync_after_warp(13, 43000).unwrap().map, 61);
        assert_eq!(sync_after_warp(19, 43000).unwrap().map, 61);
        assert_eq!(sync_after_warp(25, 100000).unwrap().map, 69);
        assert_eq!(sync_after_warp(90, 41111).unwrap().map, 58);
    }
}
