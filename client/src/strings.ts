// Every string the player sees. Code, comments and identifiers stay English.

import { ErrorCode, Execution, ExecutionMode, MatchPhase, RejectReason } from "./gen/sandtable/v1/sandtable_pb";

/** Tick → "N일차 HH시". One tick is one hour of game time; day 1 starts at tick 0. */
export function clock(tick: number): string {
  const t = Math.max(0, tick);
  const day = Math.floor(t / 24) + 1;
  const hour = t % 24;
  return `${day}일차 ${String(hour).padStart(2, "0")}시`;
}

export const S = {
  appTitle: "sandtable",

  // Join screen
  joinHeading: "참가",
  playerName: "이름",
  playerNamePlaceholder: "플레이어 이름",
  chooseFaction: "진영 선택",
  join: "참가하기",
  joining: "접속 중…",
  takenBy: (name: string) => `${name} 사용 중`,
  free: "비어 있음",
  matchLine: (id: string, phase: string, tick: number) => `방 ${id} · ${phase} · ${clock(tick)}`,
  loadingMatch: "방 정보를 불러오는 중…",
  matchLoadFailed: "방 정보를 불러오지 못했습니다. 서버가 켜져 있는지 확인하세요.",
  retry: "다시 시도",
  nameRequired: "이름을 입력하세요.",
  factionRequired: "진영을 고르세요.",

  phase: {
    [MatchPhase.UNSPECIFIED]: "알 수 없음",
    [MatchPhase.LOBBY]: "대기실",
    [MatchPhase.RUNNING]: "진행 중",
  } as Record<MatchPhase, string>,

  // Lobby
  lobbyHeading: "대기실",
  lobbyWaiting: "호스트가 게임을 시작하기를 기다리는 중입니다.",
  lobbyHostHint: "모두 모이면 시작하세요.",
  start: "시작",
  host: "호스트",
  you: "나",

  // Top bar
  pause: "일시정지",
  resume: "재개",
  paused: "일시정지됨",
  speed: "배속",
  speedHostOnly: "배속은 호스트만 바꿀 수 있습니다",
  players: "참가자",
  leave: "나가기",
  conn: {
    connecting: "연결 중…",
    open: "연결됨",
    closed: "연결 끊김",
  },
  reconnecting: "서버와 연결이 끊겼습니다. 2초마다 다시 연결합니다…",

  // Map modes
  mapMode: "지도",
  modes: { political: "정치", terrain: "지형", states: "주" } as Record<"political" | "terrain" | "states", string>,

  // Panels
  province: "프로빈스",
  state: "주",
  victoryPoints: "승점",
  supplyHub: "보급 허브",
  capitalOf: (faction: string) => `${faction}의 수도`,
  terrain: "지형",
  impassable: "통행 불가",
  controller: "통제",
  yes: "예",
  none: "없음",
  outOfSight: "시야 밖",
  inBattle: "전투 중",
  divisionsHere: "사단",
  division: "사단",
  unitType: "유형",
  strength: "병력",
  org: "조직력",
  manpower: "인력",
  stockpile: "비축",
  reserves: "예비",
  reservesHint: "진영의 인력 풀과 장비 비축. 날이 바뀔 때 보급이 닿는 사단의 손실을 채운다",
  unitStats: "능력",
  statsLine: (attack: number, defense: number, speed: number) =>
    `공격 ${attack} · 방어 ${(defense / 10).toLocaleString("ko-KR")}% · 속도 ${speed}km/시`,
  supply: "보급",
  location: "위치",
  destination: "목적지",
  holding: "정지",
  retreating: "후퇴 중",
  attacking: (name: string) => `${name} 공격 중`,
  selectedCount: (n: number) => `사단 ${n}개 선택`,
  hintSelect: "왼쪽 클릭: 선택 · Shift: 추가 · 오른쪽 클릭: 이동/공격 · Space: 일시정지 · 1–5: 배속 · Esc: 해제",
  army: "군",
  post: "자리",
  planning: "계획 보너스",
  noArmy: "군 없음",

  // Army bar (docs/operations-plan.md section 5.14)
  armies: "군",
  armyDivisions: (n: number) => `사단 ${n}`,
  noCommander: "지휘관 없음",
  commander: "지휘관",
  delay: (ticks: number) => `명령 전달 ${ticks}틱`,
  executing: {
    [Execution.UNSPECIFIED]: "?",
    [Execution.HOLD]: "전선 지키기",
    [Execution.OFFENSIVE]: "공세",
    [Execution.FALLBACK]: "물러나기",
  } as Record<Execution, string>,
  mode: "실행 방식",
  modes2: {
    [ExecutionMode.UNSPECIFIED]: "?",
    [ExecutionMode.CAREFUL]: "신중",
    [ExecutionMode.BALANCED]: "균형",
    [ExecutionMode.AGGRESSIVE]: "공격적",
  } as Record<ExecutionMode, string>,
  attack: "공세 시작",
  stopAttack: "공세 멈추기",
  fallBack: "물러나기",
  hold: "전선 지키기",
  tools: "도구",
  tool: {
    front: "전선",
    offensive: "공세선",
    fallback: "물러날 선",
    erase: "지우기",
  } as Record<"front" | "offensive" | "fallback" | "erase", string>,
  toolKeys: { front: "F", offensive: "G", fallback: "B", erase: "X" } as Record<"front" | "offensive" | "fallback" | "erase", string>,
  chain: "잇기",
  chainHint: "켜면 공세선을 마지막 단계 뒤에 잇는다 (Shift도 같다)",
  hintTool: {
    front: "국경을 따라 끌어 전선을 긋는다 · 전선 위에서 시작하거나 Shift: 더하기 · Esc: 도구 끄기",
    offensive: "적 영토에서 끌어 공세선을 긋는다 · 새 선은 마지막 단계를 대신한다 · 잇기나 Shift: 뒤에 잇기 · Esc: 도구 끄기",
    fallback: "자기 영토에서 끌어 물러날 선을 긋는다 · Esc: 도구 끄기",
    erase: "전선 위를 끌면 그 칸이 빠진다 · 공세선이나 물러날 선을 누르면 지운다 · Esc: 도구 끄기",
  } as Record<"front" | "offensive" | "fallback" | "erase", string>,
  needFront: "공세선은 전선이 있는 군만 그을 수 있습니다",
  needArmy: "먼저 아래의 군 막대에서 군을 고르세요",
  lineTooLong: "선 하나에는 프로빈스를 256개까지 담을 수 있습니다",

  // Notifications
  commandRejected: (reason: string) => `명령 거부: ${reason}`,
  reject: {
    [RejectReason.UNSPECIFIED]: "알 수 없는 이유",
    [RejectReason.MALFORMED]: "명령을 해석할 수 없습니다",
    [RejectReason.NOT_YOUR_DIVISION]: "내 사단이 아닙니다",
    [RejectReason.DIVISION_RETREATING]: "후퇴 중인 사단입니다",
    [RejectReason.UNKNOWN_PROVINCE]: "없는 프로빈스입니다",
    [RejectReason.NO_PATH]: "그곳으로 가는 경로가 없습니다",
    [RejectReason.QUEUE_FULL]: "대기 중인 명령이 너무 많습니다",
    [RejectReason.MATCH_NOT_STARTED]: "게임이 아직 시작되지 않았습니다",
    [RejectReason.NOT_YOUR_ARMY]: "내 군이 아닙니다",
    [RejectReason.INVALID_LINE]: "선에 들어갈 수 없는 칸이 있습니다",
    [RejectReason.UNKNOWN_COMMANDER]: "없는 지휘관입니다",
  } as Record<RejectReason, string>,
  error: {
    [ErrorCode.UNSPECIFIED]: "알 수 없는 오류",
    [ErrorCode.BAD_MESSAGE]: "서버가 메시지를 해석하지 못했습니다",
    [ErrorCode.UNSUPPORTED_VERSION]: "서버와 프로토콜 버전이 다릅니다",
    [ErrorCode.UNKNOWN_MATCH]: "없는 방입니다",
    [ErrorCode.UNKNOWN_FACTION]: "없는 진영입니다",
    [ErrorCode.FACTION_TAKEN]: "이미 다른 사람이 잡은 진영입니다",
    [ErrorCode.NOT_JOINED]: "참가하지 않은 연결입니다",
    [ErrorCode.NOT_HOST]: "호스트만 할 수 있습니다",
    [ErrorCode.INVALID_SPEED]: "배속은 1에서 5까지입니다",
    [ErrorCode.SLOW_CONSUMER]: "연결이 느려 서버가 끊었습니다",
    [ErrorCode.SERVER_SHUTDOWN]: "서버가 종료되었습니다",
  } as Record<ErrorCode, string>,
  destroyed: (name: string) => `${name} 소멸`,
};
