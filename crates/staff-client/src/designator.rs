//! 작전의 대상을 정하는 일만 하는 참모의 한쪽. 화면이 커서를 따라 미리보기를 그릴 때 쓴다.
//!
//! 판을 따라가지 않고 계획도 모른다. 지도만 들고 있다가, 물을 때마다 함께 받은 지금의 통제권과 공장으로
//! [`objectives::designate`]에 묻는다. 그래서 지난 뷰의 답을 낼 수 없고, 명령을 받았을 때 참모가 정하는
//! 것과 코드가 하나다.

use prost::Message;
use proto::convert::WireError;
use proto::{pb, staff as wire};
use sim::{FactionId, ProvinceId, UnitTypeId};
use staff::Map;
use staff::objectives::{self, Sites};

use crate::Error;

/// 판 하나의 지도에서 대상을 정한다.
#[derive(Debug)]
pub struct Designator {
    map: Map,
}

impl Designator {
    /// 접속할 때 받은 정적 데이터(`StaticData`)의 지도로 만든다.
    pub fn new(static_data: &[u8]) -> Result<Self, Error> {
        let map = wire::map_from_message(&pb::StaticData::decode(static_data)?)?;
        Ok(Self { map })
    }

    /// 지금 이 작전(`Task`)을 맡기면 정해질 임무(`Mission`). 맡길 수 없는 곳이면 비어 있다.
    ///
    /// 바이트의 차례: 내 진영의 번호 하나, 칸마다 통제하는 진영의 번호(0은 없음), 칸마다 공장의 레벨과
    /// 허브의 레벨, 그리고 남은 것이 `Task`다.
    pub fn designate(&self, bytes: &[u8]) -> Result<Vec<u8>, Error> {
        let short = Error::Wire(WireError("the ground of another map"));
        let cells = self.map.provinces.len();
        let Some((&us, rest)) = bytes.split_first() else {
            return Err(short);
        };
        let Some((control, rest)) = rest.split_at_checked(cells) else {
            return Err(short);
        };
        let Some((factories, rest)) = rest.split_at_checked(cells) else {
            return Err(short);
        };
        let Some((hubs, task)) = rest.split_at_checked(cells) else {
            return Err(short);
        };
        let sites = Sites { factories, hubs };
        let faction = FactionId::new(us).ok_or(WireError("no faction"))?;
        let control: Vec<_> = control.iter().map(|&owner| FactionId::new(owner)).collect();
        let task = wire::task_from_message(&pb::Task::decode(task)?);
        let mission =
            task.and_then(|task| objectives::designate(&self.map, &control, sites, faction, &task));
        Ok(mission.map_or_else(Vec::new, |mission| {
            wire::mission_message(&mission).encode_to_vec()
        }))
    }

    /// 지금 사단을 직접 보내면(우클릭) 갈 길. 떠나는 칸은 빼고 받는 칸은 넣은 칸 번호들이고, 번호마다 4바이트(리틀
    /// 엔디언)다. 갈 수 없으면 비어 있다.
    ///
    /// 바이트의 차례: 내 진영의 번호 하나, 유닛 타입 하나, 떠나는 칸과 받는 칸(4바이트씩), 그리고 칸마다 통제하는
    /// 진영의 번호(0은 없음).
    pub fn route(&self, bytes: &[u8]) -> Result<Vec<u8>, Error> {
        let short = || Error::Wire(WireError("the ground of another map"));
        let cells = self.map.provinces.len();
        let Some((&[us, unit], rest)) = bytes.split_first_chunk() else {
            return Err(short());
        };
        let Some((&from, rest)) = rest.split_first_chunk() else {
            return Err(short());
        };
        let Some((&to, control)) = rest.split_first_chunk() else {
            return Err(short());
        };
        let faction = FactionId::new(us).ok_or(WireError("no faction"))?;
        let ends = [from, to].map(|bytes| ProvinceId(u32::from_le_bytes(bytes)));
        let unit = UnitTypeId(u16::from(unit));
        if control.len() != cells
            || ends.iter().any(|p| p.index() >= cells)
            || unit.index() >= self.map.unit_types.len()
        {
            return Err(short());
        }
        let ours = |p: ProvinceId| control[p.index()] == faction.get();
        let path = staff::route(&self.map, unit, ours, ends[0], ends[1]);
        let path = path.unwrap_or_default();
        Ok(path.iter().flat_map(|p| p.0.to_le_bytes()).collect())
    }
}
