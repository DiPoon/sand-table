//! 사전식 단체법(simplex method)의 표.
//!
//! 선형계획(linear programming)은 "일차식의 제약을 지키면서 일차식 하나를 가장 크게(작게)"
//! 하는 문제이고, 단체법은 그것을 푸는 교과서의 방법이다. 변수를 둘로 나눈다.
//!
//! - **기저(basic) 변수**: 행마다 하나. 나머지 변수의 값이 정해지면 따라 정해진다.
//! - **비기저 변수**: 열마다 하나. 보통 자기 범위의 끝에 서 있다.
//!
//! 행 하나는 `기저 + Σ 계수 × 비기저 = 상수`다. 비기저 하나를 움직이면 그 열에 계수가 있는
//! 기저들이 함께 움직인다. 어느 하나가 범위의 끝에 닿을 때까지 움직이고, 먼저 닿은 것과
//! 자리를 바꾼다(피벗, pivot). 목적을 나아지게 하는 비기저가 없으면 최적이다.
//!
//! **사전식**: 목적이 여럿이고 앞의 것이 늘 먼저다. 앞의 목적이 최적이 된 뒤에는, 움직이면
//! 그 목적이 나빠지는 비기저를 모두 그 자리에 얼린다([`Tableau::improve`]의 끝). 남은
//! 비기저는 어떻게 움직여도 앞의 목적이 그대로이므로, 뒤의 목적은 남은 것만으로 푼다.
//! 얼린 열은 다시 보지 않으므로 표는 풀수록 작아진다.
//!
//! **정수만 쓴다.** 계수와 값은 2의 거듭제곱으로 나눈 고정소수점이다([`ONE`],
//! [`VALUE_ONE`]). 나머지를 버리며 생기는 어긋남은 끝에 [`super::rounding`]이 정수로 바로잡는다.
//!
//! **반드시 끝난다.** 값이 0인 기저가 많으면(퇴화) 피벗을 해도 나아가지 못하고 같은 표를
//! 맴돌 수 있다. 나아가지 못하는 걸음이 [`STALL`]번 이어지면 블랜드의 규칙(늘 번호가 가장
//! 작은 것을 고른다)으로 바꾼다. 이 규칙은 맴돌지 않는다고 증명되어 있다. 반올림 때문에
//! 증명이 어긋날 때를 위해 걸음 수에도 상한([`MOST_STEPS`])을 둔다.
//!
//! **넘치지 않는다.** 계수의 크기는 [`COEFFICIENT_LIMIT`], 값의 크기는 [`VALUE_LIMIT`] 안에
//! 있어야 한다. 둘을 지키면 곱(`i128`)을 되돌린 것도 더한 것도 `i64` 안이다. 데이터의 한도
//! (docs/economy.md)가 처음 값을 이 안에 두고, 풀다가 벗어나면 [`Tableau::is_broken`]이
//! 알린다. 걸음 수의 상한에 닿았을 때도 같다. 그때 무엇을 쓸지는 [`super::solve`]가 정한다.

use alloc::vec;
use alloc::vec::Vec;

/// 계수의 소수부의 비트 수.
const FRACTION: u32 = 40;
/// 계수 1.
pub(super) const ONE: i64 = 1 << FRACTION;
/// 이보다 작은 계수(2^−20)는 반올림의 찌꺼기로 보고 0으로 친다. 찌꺼기를 남기면 그것으로
/// 피벗하면서 표가 망가지거나, 움직여도 되는 열까지 얼린다.
const NOISE: i64 = ONE >> 20;
/// 값 1(소수부 12비트).
pub(super) const VALUE_ONE: i64 = 1 << 12;
/// 끝이 없는 범위.
pub(super) const UNBOUNDED: i64 = i64::MAX / 2;
/// 한 목적에서 나아감이 없는 피벗이 이만큼 이어지면 제자리를 도는 것을 막는 규칙으로 바꾼다.
const STALL: usize = 20;
/// 표 하나에서 걷는 걸음의 상한. 1천 칸에서 180곳이 모두 모자란 문제가 500걸음쯤이다.
const MOST_STEPS: usize = 5_000;
/// 계수의 크기의 한도: 2^14.
const COEFFICIENT_LIMIT: i64 = ONE << 14;
/// 값의 크기의 한도: 2^48(생산품의 1,000분의 1 단위로 세어 약 280조).
const VALUE_LIMIT: i64 = 1 << 60;

/// 변수의 번호.
pub(super) type Var = usize;

/// 변수가 지금 표의 어디에 있는가.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Place {
    /// 기저. 행의 번호.
    Row(usize),
    /// 비기저. 열의 번호.
    Column(usize),
    /// 얼렸다. 값이 더는 바뀌지 않는다.
    Frozen,
}

/// 변수 하나.
#[derive(Debug, Clone, Copy)]
pub(super) struct Variable {
    pub value: i64,
    pub low: i64,
    pub high: i64,
    pub place: Place,
}

/// 단체법의 표.
#[derive(Debug, Default)]
pub(super) struct Tableau {
    /// 계수. 행 `r`, 열 `c`의 것이 `[r × width + c]`에 있다.
    cells: Vec<i64>,
    /// 행 하나의 자리 수. 쓰는 열보다 넉넉하게 잡는다.
    width: usize,
    /// 행마다 기저 변수. 비운 행은 `None`.
    basic: Vec<Option<Var>>,
    /// 열마다 비기저 변수. 비운 열은 다시 쓴다.
    columns: Vec<Var>,
    /// 얼지 않은 열.
    live: Vec<usize>,
    /// 비어서 다시 쓸 수 있는 열과 행.
    free_columns: Vec<usize>,
    free_rows: Vec<usize>,
    variables: Vec<Variable>,
    /// 피벗 행의 0이 아닌 계수(임시).
    entries: Vec<(usize, i64)>,
    /// 지금까지의 걸음 수.
    steps: usize,
    /// 한도를 넘었다. 표의 값을 더 믿을 수 없다.
    broken: bool,
}

/// 두 수를 곱하고 계수의 소수부만큼 되돌린다(가까운 쪽으로 반올림). `i64`에 들어가지 않으면
/// 한도를 넘은 값을 돌려주어, 부르는 쪽의 한도 검사에 걸리게 한다.
fn mul(a: i64, b: i64) -> i64 {
    let product = i128::from(a) * i128::from(b) + i128::from(ONE / 2);
    i64::try_from(product >> FRACTION).unwrap_or(UNBOUNDED)
}

/// 찌꺼기를 0으로 만든 계수.
fn clean(entry: i64) -> i64 {
    if entry.abs() < NOISE { 0 } else { entry }
}

/// `a ÷ b`를 계수의 소수부로. 너무 크면 끝이 없는 것으로 본다.
pub(super) fn div(a: i64, b: i64) -> i64 {
    if b == ONE {
        return a;
    }
    i64::try_from(i128::from(a) * i128::from(ONE) / i128::from(b)).unwrap_or(UNBOUNDED)
}

impl Tableau {
    /// 빈 표. `rows`행과 `columns`열까지는 자리를 다시 잡지 않는다.
    pub(super) fn with_capacity(rows: usize, columns: usize) -> Self {
        Self {
            cells: Vec::with_capacity(rows * columns),
            width: columns,
            ..Self::default()
        }
    }

    /// 열의 자리를 늘린다.
    fn widen(&mut self) {
        let width = (self.width * 2).max(16);
        let mut cells = vec![0; self.basic.len() * width];
        if self.width > 0 {
            for (new, old) in cells
                .chunks_exact_mut(width)
                .zip(self.cells.chunks_exact(self.width))
            {
                new[..self.width].copy_from_slice(old);
            }
        }
        (self.cells, self.width) = (cells, width);
    }

    /// 행 하나의 계수들.
    fn row(&self, row: usize) -> &[i64] {
        &self.cells[row * self.width..(row + 1) * self.width]
    }

    fn row_mut(&mut self, row: usize) -> &mut [i64] {
        &mut self.cells[row * self.width..(row + 1) * self.width]
    }

    /// 생산품의 양(의 합)을 표의 값으로 바꾼다. 한도를 넘으면 표를 못 쓰는 것으로 표시한다.
    pub(super) fn whole(&mut self, amount: i128) -> i64 {
        self.limited(amount * i128::from(VALUE_ONE))
    }

    /// 값이 한도 안인지 본다.
    pub(super) fn limited(&mut self, value: i128) -> i64 {
        match i64::try_from(value) {
            Ok(value) if value.abs() <= VALUE_LIMIT => value,
            _ => {
                self.broken = true;
                0
            }
        }
    }

    /// 걸음 수나 수의 크기가 한도를 넘었는가.
    pub(super) fn is_broken(&self) -> bool {
        self.broken
    }

    pub(super) fn variable(&self, var: Var) -> &Variable {
        &self.variables[var]
    }

    pub(super) fn variable_mut(&mut self, var: Var) -> &mut Variable {
        &mut self.variables[var]
    }

    /// 변수 `var`가 움직일 수 있는가: 얼지 않은 열이거나, 얼지 않은 열에 매인 행이다.
    pub(super) fn is_free(&self, var: Var) -> bool {
        match self.variables[var].place {
            Place::Row(row) => {
                let entries = self.row(row);
                self.live.iter().any(|&c| entries[c] != 0)
            }
            Place::Column(_) => true,
            Place::Frozen => false,
        }
    }

    /// 모든 계수가 0인 새 행을 만들고 새 변수를 그 기저로 둔다.
    pub(super) fn add_row(&mut self, value: i64, low: i64, high: i64) -> Var {
        let var = self.variables.len();
        let row = if let Some(row) = self.free_rows.pop() {
            self.row_mut(row).fill(0);
            self.basic[row] = Some(var);
            row
        } else {
            self.cells.resize(self.cells.len() + self.width, 0);
            self.basic.push(Some(var));
            self.basic.len() - 1
        };
        self.variables.push(Variable {
            value,
            low,
            high,
            place: Place::Row(row),
        });
        var
    }

    /// 변수를 새 열에 놓는다. `parts`의 변수들의 열을 배수만큼 더한 것이 그 열이 된다.
    /// 기저인 변수의 열은 자기 행만 1인 열이다. 얼린 변수는 넣지 않는다.
    pub(super) fn place_column(&mut self, var: Var, parts: &[(Var, i64)]) {
        let column = if let Some(column) = self.free_columns.pop() {
            for row in 0..self.basic.len() {
                self.cells[row * self.width + column] = 0;
            }
            self.columns[column] = var;
            column
        } else {
            if self.columns.len() == self.width {
                self.widen();
            }
            self.columns.push(var);
            self.columns.len() - 1
        };
        for &(part, factor) in parts {
            match self.variables[part].place {
                Place::Row(row) => self.cells[row * self.width + column] += factor,
                Place::Column(from) => {
                    for row in 0..self.basic.len() {
                        let start = row * self.width;
                        let entry = self.cells[start + from];
                        if entry != 0 {
                            self.cells[start + column] += mul(entry, factor);
                        }
                    }
                }
                Place::Frozen => {}
            }
        }
        // 여러 열을 더하면 서로 지워진 자리에 찌꺼기가 남을 수 있다.
        for row in 0..self.basic.len() {
            let cell = &mut self.cells[row * self.width + column];
            self.broken |= cell.abs() > COEFFICIENT_LIMIT;
            *cell = clean(*cell);
        }
        self.variables[var].place = Place::Column(column);
        self.live.push(column);
    }

    /// 새 변수를 새 열에 놓는다([`Tableau::place_column`]).
    pub(super) fn add_column(
        &mut self,
        value: i64,
        low: i64,
        high: i64,
        parts: &[(Var, i64)],
    ) -> Var {
        let var = self.variables.len();
        self.variables.push(Variable {
            value,
            low,
            high,
            place: Place::Frozen,
        });
        self.place_column(var, parts);
        var
    }

    /// 행 `row`의 기저를 새 변수로 바꾸고, 원래 기저를 그 행만 1인 새 열로 옮긴다.
    /// `원래 = 새것 + 원래의 남은 값`으로 나눌 때 쓴다.
    pub(super) fn split(&mut self, var: Var, value: i64, low: i64, high: i64) -> Var {
        let Place::Row(row) = self.variables[var].place else {
            unreachable!("기저만 나눈다")
        };
        let new = self.variables.len();
        self.variables.push(Variable {
            value,
            low,
            high,
            place: Place::Row(row),
        });
        self.basic[row] = Some(new);
        self.place_column(var, &[(new, ONE)]);
        new
    }

    /// 새 변수 = Σ 배수 × 변수인 행을 만든다. 얼린 변수는 값에만 든다.
    pub(super) fn add_sum(&mut self, terms: &[(Var, i64)], value: i64, low: i64, high: i64) -> Var {
        let sum = self.add_row(value, low, high);
        let Place::Row(target) = self.variables[sum].place else {
            unreachable!("방금 만든 행이다")
        };
        let mut total = vec![0; self.width];
        for &(var, factor) in terms {
            match self.variables[var].place {
                Place::Row(row) => {
                    let entries = self.row(row);
                    for &c in &self.live {
                        let entry = entries[c];
                        if entry != 0 {
                            total[c] += mul(entry, factor);
                        }
                    }
                }
                Place::Column(column) => total[column] -= factor,
                Place::Frozen => {}
            }
        }
        for entry in &mut total {
            self.broken |= entry.abs() > COEFFICIENT_LIMIT;
            *entry = clean(*entry);
        }
        self.row_mut(target).copy_from_slice(&total);
        sum
    }

    /// 변수 `var`의 부호를 뒤집는다.
    pub(super) fn negate(&mut self, var: Var) {
        let Variable {
            value,
            low,
            high,
            place,
        } = self.variables[var];
        match place {
            Place::Row(row) => self.row_mut(row).iter_mut().for_each(|e| *e = -*e),
            Place::Column(column) => {
                for row in 0..self.basic.len() {
                    let cell = &mut self.cells[row * self.width + column];
                    *cell = -*cell;
                }
            }
            Place::Frozen => {}
        }
        self.variables[var] = Variable {
            value: -value,
            low: -high,
            high: -low,
            place,
        };
    }

    /// 더는 쓰지 않을 기저 변수의 행을 비운다. 얼지 않은 열에 매여 있으면 그대로 둔다.
    pub(super) fn release_if_fixed(&mut self, var: Var) {
        if let Place::Row(row) = self.variables[var].place
            && !self.is_free(var)
        {
            self.basic[row] = None;
            self.free_rows.push(row);
            self.variables[var].place = Place::Frozen;
        }
    }

    /// 열을 얼린다.
    fn freeze_column(&mut self, column: usize) {
        let at = self.live.iter().position(|&c| c == column);
        self.live.swap_remove(at.expect("얼지 않은 열이다"));
        self.variables[self.columns[column]].place = Place::Frozen;
        self.free_columns.push(column);
    }

    /// 얼지 않은 열의 수. 걸음마다 드는 시간이 이것과 행의 수에 비례한다.
    pub(super) fn live_columns(&self) -> usize {
        self.live.len()
    }

    /// 변수들 가운데 얼지 않은 열인 것의 수.
    pub(super) fn count_columns(&self, vars: impl Iterator<Item = Var>) -> usize {
        vars.filter(|&v| matches!(self.variables[v].place, Place::Column(_)))
            .count()
    }

    /// 변수들 가운데 열인 것을 지금 값에 얼린다. 기저인 것은 그대로 둔다.
    pub(super) fn freeze_columns(&mut self, vars: impl Iterator<Item = Var>) {
        for var in vars {
            if let Place::Column(column) = self.variables[var].place {
                self.variables[var].place = Place::Frozen;
                self.free_columns.push(column);
            }
        }
        let Self {
            live,
            columns,
            variables,
            ..
        } = self;
        live.retain(|&c| variables[columns[c]].place != Place::Frozen);
    }

    /// 변수를 될 수 있는 대로 작게(`increase`면 크게) 하고, 그 값을 지키는 데 걸린 열을
    /// 모두 얼린다. 앞서 푼 목적들은 그대로다.
    pub(super) fn improve(&mut self, var: Var, increase: bool) {
        if let Place::Column(column) = self.variables[var].place {
            self.step(column, increase, false);
        }
        let mut stalled = 0;
        while !self.broken
            && let Place::Row(row) = self.variables[var].place
        {
            let careful = stalled >= STALL;
            let Some((column, up)) = self.entering(row, increase, careful) else {
                // 최적이다. 움직이면 나빠지는 열을 얼린다.
                let entries = self.row(row);
                let tied: Vec<usize> = self
                    .live
                    .iter()
                    .copied()
                    .filter(|&c| entries[c] != 0)
                    .collect();
                for column in tied {
                    self.freeze_column(column);
                }
                return;
            };
            if self.step(column, up, careful) == 0 {
                stalled += 1;
            } else {
                stalled = 0;
            }
        }
        // 범위의 끝까지 갔다. 그 자리에 얼린다.
        if let Place::Column(column) = self.variables[var].place {
            self.freeze_column(column);
        }
    }

    /// 행 `row`의 기저를 나아지게 하는 비기저와 그 방향. 계수의 크기가 가장 큰 것을
    /// 고르고, `careful`이면 변수의 번호가 가장 작은 것을 고른다(블랜드의 규칙: 제자리를
    /// 돌지 않는다).
    fn entering(&self, row: usize, increase: bool, careful: bool) -> Option<(usize, bool)> {
        let mut best: Option<(i64, Var, usize, bool)> = None;
        let entries = self.row(row);
        for &column in &self.live {
            let entry = entries[column];
            if entry == 0 {
                continue;
            }
            // 기저 = 상수 − 계수 × 비기저.
            let up = (entry > 0) != increase;
            let var = self.columns[column];
            let v = &self.variables[var];
            let room = if up {
                v.high - v.value
            } else {
                v.value - v.low
            };
            if room <= 0 {
                continue;
            }
            let size = if careful { 0 } else { entry.abs() };
            let better = best.is_none_or(|(s, other, ..)| size > s || (size == s && var < other));
            if better {
                best = Some((size, var, column, up));
            }
        }
        best.map(|(_, _, column, up)| (column, up))
    }

    /// 비기저 하나를 갈 수 있는 데까지 움직인다. 움직인 만큼을 돌려준다.
    fn step(&mut self, column: usize, up: bool, careful: bool) -> i64 {
        self.steps += 1;
        self.broken |= self.steps > MOST_STEPS;
        let var = self.columns[column];
        let v = self.variables[var];
        let mut limit = if up {
            v.high - v.value
        } else {
            v.value - v.low
        };
        // (행, 그 기저, 계수의 크기, 위쪽 끝에 닿는가)
        let mut leaving: Option<(usize, Var, i64, bool)> = None;
        for row in 0..self.basic.len() {
            let entry = self.cells[row * self.width + column];
            let Some(basic) = self.basic[row] else {
                continue;
            };
            if entry == 0 {
                continue;
            }
            let b = &self.variables[basic];
            let rises = (entry > 0) != up;
            let bound = if rises { b.high } else { b.low };
            if bound.abs() >= UNBOUNDED {
                continue;
            }
            let room = (bound - b.value).abs();
            let reach = div(room, entry.abs());
            let better = match leaving {
                _ if reach < limit => true,
                Some((_, other, size, _)) if reach == limit => {
                    if careful {
                        basic < other
                    } else {
                        (entry.abs(), other) > (size, basic)
                    }
                }
                _ => false,
            };
            if better {
                limit = reach;
                leaving = Some((row, basic, entry.abs(), rises));
            }
        }
        // 범위가 없는 쪽으로는 움직이지 않는다. 움직인다면 계산이 어긋난 것이다.
        if limit >= VALUE_LIMIT {
            self.broken = true;
            return 0;
        }

        if limit > 0 {
            let moved = if up { limit } else { -limit };
            self.variables[var].value += moved;
            for row in 0..self.basic.len() {
                let entry = self.cells[row * self.width + column];
                if let Some(basic) = self.basic[row]
                    && entry != 0
                {
                    let b = &mut self.variables[basic];
                    let value = b.value - mul(entry, moved);
                    self.broken |= value.abs() > VALUE_LIMIT;
                    b.value = value.clamp(b.low, b.high);
                }
            }
        }
        if let Some((row, basic, _, rises)) = leaving {
            let b = &mut self.variables[basic];
            b.value = if rises { b.high } else { b.low };
            self.pivot(row, column);
        }
        limit
    }

    /// 행 `row`의 기저와 열 `column`의 비기저가 자리를 바꾼다.
    fn pivot(&mut self, row: usize, column: usize) {
        // 나눗셈은 비싸므로 한 번만 하고 곱한다.
        let start = row * self.width;
        let inverse = div(ONE, self.cells[start + column]);
        self.entries.clear();
        for &c in &self.live {
            let entry = self.cells[start + c];
            if entry != 0 {
                // 나가는 변수의 열은 계수가 1이던 것이다.
                let scaled = if c == column {
                    inverse
                } else {
                    mul(entry, inverse)
                };
                let scaled = clean(scaled);
                self.broken |= scaled.abs() > COEFFICIENT_LIMIT;
                self.cells[start + c] = scaled;
                if scaled != 0 {
                    self.entries.push((c, scaled));
                }
            }
        }
        if self.broken {
            return;
        }
        for (r, entries) in self.cells.chunks_exact_mut(self.width).enumerate() {
            let factor = entries[column];
            if r == row || factor == 0 {
                continue;
            }
            entries[column] = 0;
            for &(c, scaled) in &self.entries {
                let entry = entries[c] - mul(factor, scaled);
                self.broken |= entry.abs() > COEFFICIENT_LIMIT;
                entries[c] = clean(entry);
            }
        }
        let leaving = self.basic[row].expect("기저가 있는 행에서만 피벗한다");
        let entering = self.columns[column];
        self.basic[row] = Some(entering);
        self.columns[column] = leaving;
        self.variables[entering].place = Place::Row(row);
        self.variables[leaving].place = Place::Column(column);
        // 움직일 수 없는 변수(교차점의 합)의 열은 다시 볼 일이 없다.
        let v = &self.variables[leaving];
        if v.low == v.high {
            self.freeze_column(column);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 여러 열을 더해 지워진 자리의 찌꺼기는 남지 않는다. 남으면 그것으로 피벗한다.
    #[test]
    fn leftovers_of_a_sum_are_cleared() {
        let mut table = Tableau::default();
        let basic = table.add_row(10, 0, 100);
        let almost = -(ONE - 5);
        table.add_column(0, 0, 100, &[(basic, ONE), (basic, almost)]);
        assert!(!table.is_free(basic), "찌꺼기뿐인 열에 매이지 않는다");
        // 행도 같다: 거의 같은 두 행의 차이는 빈 행이다.
        let (one, other) = (table.add_row(0, 0, 100), table.add_row(0, 0, 100));
        table.add_column(0, 0, 100, &[(one, ONE), (other, ONE - 5)]);
        let sum = table.add_sum(&[(one, ONE), (other, -ONE)], 0, 0, 100);
        assert!(table.is_free(one) && !table.is_free(sum));
        assert!(!table.is_broken());
    }

    /// 한도를 넘는 값과 계수는 표를 못 쓰는 것으로 표시한다.
    #[test]
    fn numbers_beyond_the_limits_break_the_table() {
        let mut table = Tableau::default();
        assert_eq!(table.whole(1 << 60), 0);
        assert!(table.is_broken());

        let mut table = Tableau::default();
        let basic = table.add_row(0, 0, 1);
        table.add_column(0, 0, 1, &[(basic, 2 * COEFFICIENT_LIMIT)]);
        assert!(table.is_broken());
    }
}
