//! 나라 하나를 여럿이 함께 맡을 때, 누가 무엇을 맡았는가(party-plan.md §3~§5).
//!
//! 여기는 표와 그 규칙뿐이다. 누가 앉아 있는지, 무엇을 언제 보내는지는 방([`crate::room`])이 안다. 그래서 방 없이 검사할
//! 수 있다.
//!
//! 혼자 맡은 나라에서는 표를 쓰지 않는다. 모두 그 사람의 것이다. 둘째 사람이 앉을 때 [`Crew::claim_all`]로 처음 적는다.

use std::collections::{BTreeMap, BTreeSet};
use std::num::NonZeroU8;

use serde::{Deserialize, Serialize};
use sim::{ArmyId, CommanderId, CorpsRef, DivisionId, FactionId, Order, State};

/// 한 나라를 함께 맡은 사람의 번호. 1부터이고, 판이 끝날 때까지 바뀌지 않는다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct SeatId(NonZeroU8);

impl SeatId {
    /// 첫 자리. 혼자 맡은 나라에는 이것뿐이다.
    pub const FIRST: Self = Self(NonZeroU8::MIN);

    /// 번호에서 만든다. 0이면 `None`이다.
    pub fn new(value: u8) -> Option<Self> {
        NonZeroU8::new(value).map(Self)
    }

    /// 자리의 목록의 칸 번호(0부터)에서 만든다.
    ///
    /// # Panics
    ///
    /// 칸 번호가 254를 넘으면 멈춘다. 방은 자리를 그만큼 만들지 않는다.
    pub fn from_index(index: usize) -> Self {
        let value = u8::try_from(index + 1).expect("자리는 255개까지다");
        Self::new(value).expect("칸 번호 + 1은 0이 아니다")
    }

    /// 번호 그대로(1부터).
    pub fn get(self) -> u8 {
        self.0.get()
    }

    /// 자리의 목록의 칸 번호(0부터).
    pub fn index(self) -> usize {
        usize::from(self.0.get()) - 1
    }
}

/// 판에 앉은 사람 하나를 가리킨다: 어느 나라의 어느 자리인가.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Place {
    /// 나라.
    pub faction: FactionId,
    /// 그 나라의 자리.
    pub seat: SeatId,
}

impl Place {
    /// 이 나라의 첫 자리.
    pub fn first(faction: FactionId) -> Self {
        let seat = SeatId::FIRST;
        Self { faction, seat }
    }
}

/// 한 사람에게서 다른 사람에게 넘어가는 것.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Handed {
    /// 군단의 번호와 만든 틱. 그 사단이 함께 간다.
    pub corps: BTreeSet<(ArmyId, u64)>,
    /// 군단에 들지 않은 사단과 군함.
    pub divisions: BTreeSet<DivisionId>,
    /// 생산과 보급.
    pub works: bool,
}

impl Handed {
    /// 아무것도 없는가.
    pub fn is_empty(&self) -> bool {
        self.corps.is_empty() && self.divisions.is_empty() && !self.works
    }

    /// `what`에도 있는 것을 여기서 떼어 낸다.
    pub(crate) fn take(&mut self, what: &Handed) -> Handed {
        let taken = Handed {
            corps: self.corps.intersection(&what.corps).copied().collect(),
            divisions: (self.divisions.intersection(&what.divisions).copied()).collect(),
            works: self.works && what.works,
        };
        self.corps.retain(|corps| !taken.corps.contains(corps));
        self.divisions.retain(|id| !taken.divisions.contains(id));
        self.works &= !taken.works;
        taken
    }
}

/// 제 것도 아니고 나눠 주는 사람도 아니어서 넘길 수 없다.
#[derive(Debug, PartialEq, Eq)]
pub struct NotYours;

/// 나라 하나에서 누가 무엇을 맡았는지의 표.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Crew {
    /// 총사령관. 지금 앉아 있지 않을 수도 있다.
    pub commander: SeatId,
    /// 총사령관이 임명한 인사참모. 없으면 총사령관이 겸한다.
    pub personnel: Option<SeatId>,
    /// 생산과 보급을 맡은 사람.
    pub works: SeatId,
    /// 군단마다 맡은 사람. 해체한 군단의 번호는 다시 쓰이므로 만든 틱까지 적는다.
    corps: BTreeMap<(ArmyId, u64), SeatId>,
    /// 따로 적어 둔 사단과 군함. 군단의 것보다 앞선다. 지금은 군단에 들지 않은 것만 적는다.
    divisions: BTreeMap<DivisionId, SeatId>,
    /// 마지막으로 맞췄을 때 사단마다 맡고 있던 사람. 군단의 것을 따르는 사단까지 모두 있다. 군단에서 빠지거나 군단이 해체된
    /// 사단이 누구의 것이었는지를 이것으로 안다. 적어 두지 않고 [`Crew::follow`]가 다시 만든다.
    last: BTreeMap<DivisionId, SeatId>,
}

impl Crew {
    /// 아직 아무것도 적지 않은 표. 총사령관의 자리는 부르는 쪽이 정한다.
    pub fn new(commander: SeatId) -> Self {
        Self {
            commander,
            personnel: None,
            works: commander,
            corps: BTreeMap::new(),
            divisions: BTreeMap::new(),
            last: BTreeMap::new(),
        }
    }

    /// 군단마다 맡은 사람. 번호 순이다.
    pub fn corps(&self) -> impl Iterator<Item = (CorpsRef, SeatId)> {
        let corps = self.corps.iter();
        corps.map(|(&(id, founded), &seat)| (CorpsRef { id, founded }, seat))
    }

    /// 따로 적어 둔 사단마다 맡은 사람. 번호 순이다.
    pub fn divisions(&self) -> impl Iterator<Item = (DivisionId, SeatId)> {
        self.divisions.iter().map(|(&id, &seat)| (id, seat))
    }

    /// 무엇이라도 맡은 사람들. 번호 순이다.
    pub(crate) fn holders(&self) -> BTreeSet<SeatId> {
        let listed = self.corps.values().chain(self.divisions.values());
        listed.copied().chain([self.works]).collect()
    }

    /// 모두를 한 사람의 것으로 적는다.
    pub fn claim_all(&mut self, state: &State, faction: FactionId, seat: SeatId) {
        self.works = seat;
        self.corps.clear();
        self.divisions.clear();
        self.last.clear();
        // 모르는 것은 생산을 맡은 사람의 것이 되므로 모두 이 사람의 것이 된다.
        self.follow(state, faction);
    }

    /// 표를 지금 상태에 맞춘다: 없어진 것은 지우고, 새로 생긴 것은 맡을 사람을 적는다. 표가 달라졌으면 참이다.
    ///
    /// - 새 군단은 그것을 만든 사람의 것이다. 제 사단으로만 만들 수 있으므로, 그 사단을 맡던 사람이다.
    /// - 새 사단은 군단으로 나왔으면 그 군단을, 아니면 생산을 맡은 사람의 것이다.
    /// - 군단에서 빠진 사단은 그 군단을 맡던 사람의 것으로 남는다.
    pub fn follow(&mut self, state: &State, faction: FactionId) -> bool {
        let own = || state.divisions.iter().filter(move |d| d.faction == faction);
        let armies = state.armies.iter();
        let armies = armies.filter(|a| a.faction == faction && !a.vacant);

        let mut corps = BTreeMap::new();
        for army in armies {
            let key = (army.id, army.founded);
            let founder = || {
                let mut troops = own().filter(|d| d.army == Some(army.id));
                troops.find_map(|d| self.last.get(&d.id))
            };
            let holder = self.corps.get(&key).or_else(founder);
            corps.insert(key, holder.copied().unwrap_or(self.works));
        }
        let mut divisions = BTreeMap::new();
        let mut last = BTreeMap::new();
        for division in own() {
            let id = division.id;
            let corps = corps_of(state, division.army).and_then(|key| corps.get(&key));
            let holder = if let Some(&holder) = corps {
                holder
            } else {
                let before = self.divisions.get(&id).or_else(|| self.last.get(&id));
                let holder = before.copied().unwrap_or(self.works);
                divisions.insert(id, holder);
                holder
            };
            last.insert(id, holder);
        }
        let changed = corps != self.corps || divisions != self.divisions;
        self.corps = corps;
        self.divisions = divisions;
        self.last = last;
        changed
    }

    /// 표가 이 상태와 맞는가: 살아 있는 사단과 군단마다 맡은 사람이 꼭 하나 적혀 있고, 없는 것은 적혀 있지 않다. 참모는 표가
    /// 겹치거나 빠진 데가 없다고 믿고 저마다 제 것만 움직인다.
    pub(crate) fn fits(&self, state: &State, faction: FactionId) -> bool {
        let own = || state.divisions.iter().filter(move |d| d.faction == faction);
        let corps = state.armies.iter();
        let corps = corps.filter(|a| a.faction == faction && !a.vacant);
        let corps: BTreeSet<_> = corps.map(|a| (a.id, a.founded)).collect();
        // 군단의 사단은 군단을 따른다. 나머지만 따로 적는다.
        let loose = own().filter(|d| corps_of(state, d.army).is_none_or(|c| !corps.contains(&c)));
        self.corps.keys().eq(&corps)
            && self.divisions.keys().copied().eq(loose.map(|d| d.id))
            && own().all(|d| self.holder(d.id).is_some())
    }

    /// 살아 있는 이 나라의 사단을 맡은 사람. 이 나라의 사단이 아니거나 없으면 `None`이다.
    pub fn holder(&self, id: DivisionId) -> Option<SeatId> {
        self.last.get(&id).copied()
    }

    /// 이 나라의 군단을 맡은 사람. 이 나라의 군단이 아니거나, 해체됐거나, 그 번호의 다른 군단이면 `None`이다.
    pub fn leader(&self, corps: CorpsRef) -> Option<SeatId> {
        self.corps.get(&(corps.id, corps.founded)).copied()
    }

    /// 이 사람이 이 명령을 낼 수 있는가. `head`는 지금 총사령관의 일을 하는 사람이다.
    ///
    /// 보는 것은 명령이 가리키는 것을 이 사람이 맡았는가 하나다. 이 나라의 것이 아니거나 없는 것을 가리키면 참이다: 그
    /// 까닭은 엔진이 말하고, 그래야 여기서 새로 알 수 있는 것이 없다.
    pub fn allows(&self, seat: SeatId, head: SeatId, order: &Order, state: &State) -> bool {
        let mine = |holder: Option<SeatId>| holder.is_none_or(|holder| holder == seat);
        match order {
            Order::March { division, .. } | Order::Halt { division } => {
                mine(self.holder(*division))
            }
            // 어디로 옮기는지는 보지 않는다. 남의 군단에 넣어 주는 것은 되고, 빼 오는 것은 그 사단이 그 사람의 것이라 안 된다.
            Order::Assign { divisions, .. } => divisions.iter().all(|&id| mine(self.holder(id))),
            Order::SetCommander { army, commander } => {
                let taken_from = commander.and_then(|c| self.led_by(c, state));
                mine(self.leader(*army)) && mine(taken_from)
            }
            Order::DissolveCorps { army } => mine(self.leader(*army)),
            Order::Build { .. }
            | Order::BuildRail { .. }
            | Order::Raise { .. }
            | Order::PauseWorks { .. }
            | Order::CancelWorks { .. }
            | Order::Demolish { .. }
            | Order::DemolishRail { .. }
            | Order::Send { .. }
            | Order::CancelSends { .. } => self.works == seat,
            Order::Surrender => head == seat,
        }
    }

    /// 이 군단장이 지금 이끄는 이 나라의 군단을 맡은 사람.
    fn led_by(&self, commander: CommanderId, state: &State) -> Option<SeatId> {
        let mut armies = state.armies.iter().filter(|a| !a.vacant);
        armies.find_map(|a| {
            let led = a.commander == Some(commander);
            led.then(|| self.leader(a.id.since(a.founded))).flatten()
        })
    }

    /// `by`가 `what`을 `to`에게 넘긴다. `dealer`는 지금 나눠 주는 일을 하는 사람이고, 남의 것도 옮길 수 있다.
    ///
    /// 그 사이에 없어진 것과 이미 받을 사람의 것은 건너뛴다. 하나라도 넘길 수 없으면 아무것도 넘기지 않는다. 돌려주는 것은
    /// 누구에게서 무엇이 갔는가이다.
    ///
    /// 군단에 든 사단 하나를 따로 넘기는 것은 아직 받지 않는다.
    pub fn hand(
        &mut self,
        by: SeatId,
        dealer: SeatId,
        what: &Handed,
        to: SeatId,
    ) -> Result<BTreeMap<SeatId, Handed>, NotYours> {
        let mut given: BTreeMap<SeatId, Handed> = BTreeMap::new();
        let may = |holder: SeatId| holder == by || dealer == by;
        for &key in &what.corps {
            match self.corps.get(&key).copied() {
                Some(holder) if !may(holder) => return Err(NotYours),
                Some(holder) if holder != to => {
                    given.entry(holder).or_default().corps.insert(key);
                }
                Some(_) | None => {}
            }
        }
        for &id in &what.divisions {
            match (self.holder(id), self.divisions.contains_key(&id)) {
                (Some(_), false) => return Err(NotYours),
                (Some(holder), true) if !may(holder) => return Err(NotYours),
                (Some(holder), true) if holder != to => {
                    given.entry(holder).or_default().divisions.insert(id);
                }
                (Some(_) | None, _) => {}
            }
        }
        if what.works {
            if !may(self.works) {
                return Err(NotYours);
            }
            if self.works != to {
                given.entry(self.works).or_default().works = true;
            }
        }
        for handed in given.values() {
            self.put(handed, to);
        }
        Ok(given)
    }

    /// `what`이 넘어가기 전의 표: 지금 `holder`가 맡고 있는 것만 `from`에게 되돌려 적는다. 그사이에 없어졌거나 또 다른 사람에게
    /// 간 것은 그대로다.
    pub(crate) fn before(
        &self,
        what: &Handed,
        from: SeatId,
        holder: SeatId,
        state: &State,
        faction: FactionId,
    ) -> Self {
        let mut before = self.clone();
        before.put(&self.held_of(what, holder), from);
        before.follow(state, faction);
        before
    }

    /// `what` 가운데 지금 `holder`가 맡고 있는 것.
    pub(crate) fn held_of(&self, what: &Handed, holder: SeatId) -> Handed {
        let all = self.all_of(holder);
        Handed {
            corps: what.corps.intersection(&all.corps).copied().collect(),
            divisions: (what.divisions.intersection(&all.divisions).copied()).collect(),
            works: what.works && all.works,
        }
    }

    /// `from`이 맡은 것 모두.
    pub fn all_of(&self, from: SeatId) -> Handed {
        let corps = self.corps.iter().filter(|&(_, &seat)| seat == from);
        let divisions = self.divisions().filter(|&(_, seat)| seat == from);
        Handed {
            corps: corps.map(|(&key, _)| key).collect(),
            divisions: divisions.map(|(id, _)| id).collect(),
            works: self.works == from,
        }
    }

    /// 적는다. 군단의 사단이 누구의 것인지는 부르는 쪽이 곧 [`Crew::follow`]로 맞춘다.
    fn put(&mut self, what: &Handed, to: SeatId) {
        for &key in &what.corps {
            self.corps.insert(key, to);
        }
        for &id in &what.divisions {
            self.divisions.insert(id, to);
        }
        if what.works {
            self.works = to;
        }
    }

    /// 디스크에 적을 꼴.
    pub(crate) fn record(&self, names: Vec<String>) -> CrewRecord {
        let corps = self.corps.iter();
        CrewRecord {
            names,
            commander: self.commander,
            personnel: self.personnel,
            works: self.works,
            corps: corps.map(|(&(id, at), &seat)| (id.0, at, seat)).collect(),
            divisions: self.divisions().map(|(id, seat)| (id.0, seat)).collect(),
        }
    }
}

/// 상태에서 이 번호의 군단의 열쇠.
fn corps_of(state: &State, army: Option<ArmyId>) -> Option<(ArmyId, u64)> {
    let army = state.army(army?)?;
    Some((army.id, army.founded))
}

/// 판의 디렉토리에 적는 나라 하나의 사람들과 표(persistence.md §7).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct CrewRecord {
    /// 자리마다 마지막으로 앉은 사람의 이름.
    names: Vec<String>,
    commander: SeatId,
    personnel: Option<SeatId>,
    works: SeatId,
    /// 군단의 번호, 만든 틱, 맡은 사람.
    corps: Vec<(u32, u64, SeatId)>,
    divisions: Vec<(u32, SeatId)>,
}

impl CrewRecord {
    /// 자리의 이름들과 표. 없는 자리를 가리키거나 자리가 너무 많으면 `None`이다.
    pub(crate) fn open(self) -> Option<(Vec<String>, Crew)> {
        let Self {
            names,
            commander,
            personnel,
            works,
            corps,
            divisions,
        } = self;
        let mut named = vec![commander, works];
        named.extend(personnel);
        named.extend(corps.iter().map(|&(.., seat)| seat));
        named.extend(divisions.iter().map(|&(_, seat)| seat));
        let most = usize::from(u8::MAX); // 그보다 많으면 번호를 붙일 수 없다
        if names.len() > most || named.iter().any(|seat| seat.index() >= names.len()) {
            return None;
        }
        let corps = corps.into_iter();
        let divisions = divisions.into_iter();
        let crew = Crew {
            commander,
            personnel,
            works,
            corps: corps
                .map(|(id, at, seat)| ((ArmyId(id), at), seat))
                .collect(),
            divisions: divisions.map(|(id, seat)| (DivisionId(id), seat)).collect(),
            last: BTreeMap::new(),
        };
        Some((names, crew))
    }
}

#[cfg(test)]
mod tests {
    use sim::testkit::{add_army, add_division, grid, sample_commanders, without_products};
    use sim::{Build, Command, Engine, Membership, ProvinceId, UnitTypeId};

    use super::*;

    const A: ArmyId = ArmyId(1);
    const B: ArmyId = ArmyId(2);
    /// 상대의 군단.
    const THEIRS: ArmyId = ArmyId(3);
    /// 처음에 A에 든 사단 둘, B에 든 사단 하나, 군단 없는 사단 하나, 상대의 사단 하나.
    const IN_A: [DivisionId; 2] = [DivisionId(1), DivisionId(2)];
    const IN_B: DivisionId = DivisionId(3);
    const LOOSE: DivisionId = DivisionId(4);
    const ENEMY: DivisionId = DivisionId(5);

    fn seat(number: u8) -> SeatId {
        SeatId::new(number).unwrap()
    }

    fn us() -> FactionId {
        FactionId::from_index(0)
    }

    /// 첫 사람이 모두 맡은 나라와 그 판.
    struct Game {
        engine: Engine,
        state: State,
        crew: Crew,
    }

    impl Game {
        fn new() -> Self {
            let mut world = grid(8, 1, 2, 0);
            without_products(&mut world);
            world.commanders = sample_commanders();
            add_army(&mut world, 0, "A");
            add_army(&mut world, 0, "B");
            add_army(&mut world, 1, "C");
            add_division(&mut world, 0, 0, Some(A));
            add_division(&mut world, 0, 0, Some(A));
            add_division(&mut world, 0, 1, Some(B));
            add_division(&mut world, 0, 1, None);
            add_division(&mut world, 1, 7, Some(THEIRS));
            world.armies[1].commander = CommanderId::new(1);
            let mut engine = Engine::new(world);
            let state = engine.initial_state(7);
            let mut crew = Crew::new(seat(1));
            crew.claim_all(&state, us(), seat(1));
            Self {
                engine,
                state,
                crew,
            }
        }

        /// 둘째 사람이 B를 맡는다.
        fn shared() -> Self {
            let mut game = Self::new();
            game.give(&corps(B), 2);
            game
        }

        fn give(&mut self, what: &Handed, to: u8) {
            let first = seat(1);
            self.crew.hand(first, first, what, seat(to)).unwrap();
            self.crew.follow(&self.state, us());
        }

        /// 이 명령으로 한 틱. 표가 달라졌는지를 돌려준다.
        fn step(&mut self, order: Order) -> bool {
            let command = Command {
                faction: us(),
                order,
            };
            let result = self.engine.step(&mut self.state, &[command]);
            assert!(result.rejections.is_empty(), "{:?}", result.rejections);
            self.crew.follow(&self.state, us())
        }

        /// 이 명령을 낼 수 있는 사람들. 총사령관의 일은 첫 사람이 한다.
        fn allowed(&self, order: &Order) -> Vec<u8> {
            let may = |&n: &u8| self.crew.allows(seat(n), seat(1), order, &self.state);
            (1..=2).filter(may).collect()
        }

        fn named(&self, id: ArmyId) -> CorpsRef {
            id.since(self.state.army(id).unwrap().founded)
        }
    }

    fn corps(id: ArmyId) -> Handed {
        Handed {
            corps: BTreeSet::from([(id, 0)]),
            ..Handed::default()
        }
    }

    fn divisions(ids: &[DivisionId]) -> Handed {
        Handed {
            divisions: ids.iter().copied().collect(),
            ..Handed::default()
        }
    }

    fn works() -> Handed {
        Handed {
            works: true,
            ..Handed::default()
        }
    }

    fn assign(ids: &[DivisionId], to: Membership) -> Order {
        let divisions = ids.to_vec();
        Order::Assign { divisions, to }
    }

    fn halt(division: DivisionId) -> Order {
        Order::Halt { division }
    }

    #[test]
    fn a_division_is_with_its_corps_and_a_loose_one_by_itself() {
        let mut game = Game::shared();
        assert_eq!(game.crew.holder(IN_A[0]), Some(seat(1)));
        assert_eq!(game.crew.holder(IN_B), Some(seat(2)));
        assert_eq!(game.crew.holder(ENEMY), None);
        let written: Vec<_> = game.crew.divisions().collect();
        assert_eq!(written, [(LOOSE, seat(1))]);
        game.give(&divisions(&[LOOSE]), 2);
        assert_eq!(game.crew.holder(LOOSE), Some(seat(2)));
    }

    #[test]
    fn nobody_orders_what_another_has() {
        let game = Game::shared();
        let march = |division| Order::March {
            division,
            path: vec![ProvinceId(2)],
            afresh: false,
        };
        assert_eq!(game.allowed(&halt(IN_A[0])), [1]);
        assert_eq!(game.allowed(&march(IN_B)), [2]);
        assert_eq!(game.allowed(&halt(LOOSE)), [1]);
        // 남의 군단에 넣어 주는 것은 되고, 빼 오는 것은 안 된다. 섞여 있어도 안 된다.
        let b = Membership::Corps(game.named(B));
        let a = Membership::Corps(game.named(A));
        assert_eq!(game.allowed(&assign(&IN_A, b)), [1]);
        assert_eq!(game.allowed(&assign(&[IN_B], a)), [2]);
        assert_eq!(game.allowed(&assign(&[IN_A[0], IN_B], a)), [0_u8; 0]);
        let dissolve = Order::DissolveCorps {
            army: game.named(B),
        };
        assert_eq!(game.allowed(&dissolve), [2]);
    }

    /// 1번 지휘관은 B를 이끈다.
    #[test]
    fn nobody_takes_the_commander_of_a_corps_another_has() {
        let game = Game::shared();
        let set = |army, commander| Order::SetCommander {
            army: game.named(army),
            commander: CommanderId::new(commander),
        };
        assert_eq!(game.allowed(&set(A, 2)), [1]);
        assert_eq!(game.allowed(&set(A, 1)), [0_u8; 0]);
        assert_eq!(game.allowed(&set(B, 1)), [2]);
    }

    #[test]
    fn production_is_for_one_and_surrender_for_the_commander() {
        let mut game = Game::shared();
        let build = Order::Build {
            facility: Build::Hub,
            provinces: vec![ProvinceId(0)],
            level: 1,
            by: None,
        };
        let raise = Order::Raise {
            at: ProvinceId(0),
            unit_type: UnitTypeId(0),
            army: Some(game.named(A)),
            count: 1,
            by: None,
        };
        let send = Order::Send {
            path: vec![ProvinceId(0), ProvinceId(1)],
            amount: 1,
        };
        for order in [&build, &raise, &send] {
            assert_eq!(game.allowed(order), [1]);
        }
        game.give(&works(), 2);
        for order in [&build, &raise, &send] {
            assert_eq!(game.allowed(order), [2]);
        }
        assert_eq!(game.allowed(&Order::Surrender), [1]);
        assert!(
            game.crew
                .allows(seat(2), seat(2), &Order::Surrender, &game.state)
        );
    }

    /// 없는 것과 상대의 것에는 아무 말도 하지 않는다. 엔진이 지금의 사유로 거부한다.
    #[test]
    fn what_is_not_the_factions_own_is_left_to_the_engine() {
        let game = Game::shared();
        let everybody = [1, 2];
        assert_eq!(game.allowed(&halt(ENEMY)), everybody);
        assert_eq!(game.allowed(&halt(DivisionId(999))), everybody);
        let of_nobody = [THEIRS.since(0), ArmyId(99).since(0), B.since(5)];
        for army in of_nobody {
            assert_eq!(game.allowed(&Order::DissolveCorps { army }), everybody);
            let commander = CommanderId::new(2);
            let set = Order::SetCommander { army, commander };
            assert_eq!(game.allowed(&set), everybody);
        }
    }

    #[test]
    fn a_new_corps_is_for_who_founded_it() {
        let mut game = Game::shared();
        assert!(game.step(assign(&[IN_B], Membership::New)));
        let holders: Vec<_> = game.crew.corps().map(|(_, seat)| seat.get()).collect();
        assert_eq!(holders.iter().filter(|&&s| s == 2).count(), 2);
        assert_eq!(game.crew.holder(IN_B), Some(seat(2)));
    }

    /// 해체한 자리의 번호를 다시 쓰는 군단은 다른 군단이다.
    #[test]
    fn a_reused_number_is_another_corps() {
        let mut game = Game::shared();
        let old = game.named(B);
        game.step(Order::DissolveCorps { army: old });
        game.step(assign(&[IN_A[0]], Membership::New));
        let new = game.state.division(IN_A[0]).unwrap().army.unwrap();
        assert_eq!(new, B);
        assert_eq!(game.crew.leader(old), None);
        assert_eq!(game.crew.leader(game.named(B)), Some(seat(1)));
    }

    /// 한 틱에 해체되고 다시 쓰여도 그렇다. 앞 군단을 맡던 사람의 것이 되지 않고, 앞 군단을 가리킨 것은 새 군단에 닿지 않는다.
    #[test]
    fn a_number_reused_in_the_same_tick_is_another_corps() {
        let mut game = Game::shared();
        let old = game.named(B);
        let faction = us();
        let orders = [
            Order::DissolveCorps { army: old },
            assign(&[IN_A[0]], Membership::New),
        ];
        let commands = orders.map(|order| Command { faction, order });
        let result = game.engine.step(&mut game.state, &commands);
        assert!(result.rejections.is_empty(), "{:?}", result.rejections);
        game.crew.follow(&game.state, us());
        let new = game.named(B);
        assert_ne!(new, old);
        assert_eq!(game.crew.leader(new), Some(seat(1)));
        assert_eq!(game.crew.holder(IN_A[0]), Some(seat(1)));
        let given = game.crew.hand(seat(1), seat(1), &corps(B), seat(2));
        assert_eq!(given, Ok(BTreeMap::new()));
    }

    #[test]
    fn who_had_the_corps_keeps_the_divisions_it_leaves() {
        let mut game = Game::shared();
        game.give(&works(), 2);
        assert!(game.step(assign(&[IN_A[1]], Membership::Independent)));
        assert_eq!(game.crew.holder(IN_A[1]), Some(seat(1)));
        let army = game.named(A);
        assert!(game.step(Order::DissolveCorps { army }));
        assert_eq!(game.crew.holder(IN_A[0]), Some(seat(1)));
        // 넣어 준 사단은 그 군단을 맡은 사람의 것이 된다.
        let b = Membership::Corps(game.named(B));
        assert!(game.step(assign(&[IN_A[0]], b)));
        assert_eq!(game.crew.holder(IN_A[0]), Some(seat(2)));
        assert!(!game.step(halt(IN_A[0])), "nothing has changed");
    }

    #[test]
    fn a_new_division_is_for_its_corps_or_for_production() {
        let mut game = Game::shared();
        game.give(&works(), 2);
        let mut raised = game.state.divisions[0].clone();
        raised.id = DivisionId(90);
        game.state.divisions.push(raised.clone());
        raised.id = DivisionId(91);
        raised.army = None;
        game.state.divisions.push(raised);
        assert!(game.crew.follow(&game.state, us()));
        assert_eq!(game.crew.holder(DivisionId(90)), Some(seat(1)));
        assert_eq!(game.crew.holder(DivisionId(91)), Some(seat(2)));
        // 죽은 것은 지운다.
        game.state.divisions.retain(|d| d.id != DivisionId(91));
        assert!(game.crew.follow(&game.state, us()));
        assert_eq!(game.crew.holder(DivisionId(91)), None);
    }

    #[test]
    fn one_gives_what_is_theirs_and_the_dealer_gives_anything() {
        let mut game = Game::shared();
        let before = game.crew.clone();
        let (one, two) = (seat(1), seat(2));
        for theirs in [corps(A), divisions(&[LOOSE]), works()] {
            assert_eq!(game.crew.hand(two, one, &theirs, two), Err(NotYours));
        }
        // 하나라도 안 되면 아무것도 넘기지 않는다.
        let mut mixed = corps(A);
        mixed.corps.insert((B, 0));
        assert_eq!(game.crew.hand(two, one, &mixed, one), Err(NotYours));
        // 군단에 든 사단 하나를 따로 넘기지는 못한다.
        assert_eq!(
            game.crew.hand(one, one, &divisions(&[IN_A[0]]), two),
            Err(NotYours)
        );
        assert_eq!(game.crew, before);

        let given = game.crew.hand(two, one, &corps(B), one).unwrap();
        assert_eq!(given, BTreeMap::from([(two, corps(B))]));
        game.give(&corps(B), 2);
        // 나눠 주는 사람은 남의 것도 옮긴다. 이미 받을 사람의 것과 없는 것은 건너뛴다.
        mixed.corps.insert((ArmyId(99), 0));
        mixed.divisions.insert(ENEMY);
        let given = game.crew.hand(one, one, &mixed, one).unwrap();
        assert_eq!(given, BTreeMap::from([(two, corps(B))]));
    }

    #[test]
    fn all_of_one_goes_over() {
        let mut game = Game::shared();
        game.give(&works(), 2);
        let all = game.crew.all_of(seat(2));
        assert_eq!((all.works, all.corps.len()), (true, 1));
        game.give(&all, 1);
        assert!(game.crew.all_of(seat(2)).is_empty());
        assert_eq!(game.crew.holder(IN_B), Some(seat(1)));
    }

    #[test]
    fn a_record_reads_back_the_same() {
        let mut game = Game::shared();
        game.give(&divisions(&[LOOSE]), 2);
        let names = vec!["one".to_owned(), "two".to_owned()];
        let text = serde_json::to_string(&game.crew.record(names.clone())).unwrap();
        let record: CrewRecord = serde_json::from_str(&text).unwrap();
        let (read, mut crew) = record.clone().open().unwrap();
        assert_eq!(read, names);
        assert!(!crew.follow(&game.state, us()));
        assert_eq!(crew, game.crew);
        // 없는 자리를 가리키는 기록은 읽지 않는다.
        let short = CrewRecord {
            names: vec!["one".to_owned()],
            ..record.clone()
        };
        assert!(short.open().is_none());
        // 번호를 붙일 수 없을 만큼 많은 자리도 그렇다.
        for (count, opens) in [(255, true), (256, false)] {
            let names = vec!["one".to_owned(); count];
            let many = CrewRecord {
                names,
                ..record.clone()
            };
            assert_eq!(many.open().is_some(), opens);
        }
    }
}
