//! 이 서버가 여는 지도들. 켤 때 모두 읽어 두고, 방과 HTTP가 함께 본다.
//!
//! 지도마다 시나리오에서 만든 세계와 상대의 방침, 화면에 보낼 정적 데이터를 한 벌 둔다. 방이 지도를 바꿀 때 디스크를
//! 읽지 않으므로 그동안 멈추지 않고, 데이터가 틀린 것도 켤 때 안다.

use std::path::Path;
use std::sync::Arc;

use data::{LoadError, Menu};
use opponent::Written;
use proto::pb;
use sim::{Hash, World};

/// 지도 하나.
#[derive(Debug)]
pub struct Map {
    /// 시나리오의 세계. 제한 시간은 시나리오에 적힌 것이다.
    pub world: World,
    /// 나라마다 시나리오에 적힌 상대의 방침. 나라의 번호 순이고, 나라의 수만큼 있다.
    pub policies: Vec<Written>,
    /// `Welcome.static`과 `GET /api/map`.
    pub static_data: pb::StaticData,
    /// 세계의 데이터 해시. 로그의 헤더에 적는다.
    pub data_hash: Hash,
}

impl Map {
    /// 읽어 둔 세계로 만든다. 방침이 모자란 나라는 치는 나라다.
    pub fn new(world: World, mut policies: Vec<Written>) -> Map {
        policies.resize(world.factions.len(), Written::default());
        Map {
            static_data: proto::convert::static_data(&world),
            data_hash: world.data_hash(),
            world,
            policies,
        }
    }

    /// 데이터 디렉토리에서 시나리오 하나를 읽는다.
    fn load(dir: &Path, scenario: &str) -> Result<Map, LoadError> {
        let (world, policies) = data::load_with_policies(dir, scenario)?;
        let policies = policies.into_iter().map(crate::seat::written).collect();
        Ok(Map::new(world, policies))
    }

    /// 시나리오의 이름. 지도를 가리킬 때는 늘 이것을 쓴다.
    pub fn scenario(&self) -> &str {
        &self.world.scenario
    }

    /// 키가 `key`인 나라의 칸 번호(0부터).
    pub fn faction(&self, key: &str) -> Option<usize> {
        self.world.factions.iter().position(|f| f.key == key)
    }
}

/// 같은 시나리오를 같은 데이터로 읽었으면 같은 지도다.
impl PartialEq for Map {
    fn eq(&self, other: &Map) -> bool {
        self.scenario() == other.scenario() && self.data_hash == other.data_hash
    }
}

impl Eq for Map {}

/// 고를 수 있는 지도 전부.
#[derive(Debug)]
pub struct Maps {
    /// 화면에 보이는 차례다.
    maps: Vec<Arc<Map>>,
    /// 아무도 고르지 않은 새 방이 여는 지도.
    first: Arc<Map>,
    tutorial: Option<String>,
    versus: Option<String>,
}

impl Maps {
    /// 지도가 하나뿐인 목록. 테스트와 도구가 쓴다.
    pub fn only(world: World, policies: Vec<Written>) -> Arc<Maps> {
        Maps::of(vec![Map::new(world, policies)], None, None)
    }

    /// 읽어 둔 지도들의 목록. 첫 번째를 새 방이 연다.
    ///
    /// # Panics
    ///
    /// 지도가 하나도 없으면 멈춘다.
    pub fn of(maps: Vec<Map>, tutorial: Option<String>, versus: Option<String>) -> Arc<Maps> {
        let maps: Vec<Arc<Map>> = maps.into_iter().map(Arc::new).collect();
        let first = Arc::clone(maps.first().expect("지도는 하나 이상이다"));
        Arc::new(Maps {
            maps,
            first,
            tutorial,
            versus,
        })
    }

    /// `data/menu.yaml`의 지도와 새 방이 열 `first`를 모두 읽는다. `first`가 목록에 없으면 끝에 더한다.
    pub fn load(dir: &Path, first: &str) -> Result<Arc<Maps>, LoadError> {
        let Menu {
            maps: mut names,
            tutorial,
            versus,
        } = data::menu(dir)?;
        if !names.iter().any(|name| name == first) {
            names.push(first.to_string());
        }
        // 큰 지도는 읽는 데 오래 걸린다. 지도마다 스레드 하나가 읽는다.
        let maps: Vec<Arc<Map>> = std::thread::scope(|scope| {
            let loading: Vec<_> = names
                .iter()
                .map(|name| scope.spawn(move || Map::load(dir, name)))
                .collect();
            loading
                .into_iter()
                .map(|thread| thread.join().expect("지도를 읽다가 패닉하지 않는다"))
                .map(|map| map.map(Arc::new))
                .collect::<Result<_, LoadError>>()
        })?;
        let first = maps.iter().find(|map| map.scenario() == first);
        Ok(Arc::new(Maps {
            first: Arc::clone(first.expect("바로 위에서 더했다")),
            maps,
            tutorial: Some(tutorial),
            versus: Some(versus),
        }))
    }

    /// 시나리오의 이름으로 찾는다.
    pub fn get(&self, scenario: &str) -> Option<&Arc<Map>> {
        self.maps.iter().find(|map| map.scenario() == scenario)
    }

    /// 아무도 고르지 않은 새 방이 여는 지도.
    pub fn first(&self) -> &Arc<Map> {
        &self.first
    }

    /// 튜토리얼이 여는 지도의 이름.
    pub fn tutorial(&self) -> Option<&str> {
        self.tutorial.as_deref()
    }

    /// 대전이 여는 지도의 이름.
    pub fn versus(&self) -> Option<&str> {
        self.versus.as_deref()
    }

    /// 화면에 보이는 차례로 전부.
    pub fn iter(&self) -> impl Iterator<Item = &Arc<Map>> {
        self.maps.iter()
    }

    /// 가장 큰 지도의 칸의 수. 메시지의 크기를 여기에 맞춘다.
    pub fn most_provinces(&self) -> usize {
        let sizes = self.maps.iter().map(|map| map.world.provinces.len());
        sizes.max().unwrap_or_default()
    }
}
