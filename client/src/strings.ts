// Every string the player sees. Code, comments and identifiers stay English.

import type { ArmyEventKind } from "./notices";
import type { Tool } from "./ops";
import type { Part } from "./perf";
import type { Advice } from "./lack";
import type { Doing } from "./roster";
import type { Enemies, Fought, Watched } from "./sea-news";
import type { BuildTool } from "./works";
import { DefeatCause, ErrorCode, Halt, MatchPhase, RejectReason, Stance } from "./gen/sandtable/v1/sandtable_pb";
import { BrokenEscort_Reason, Lack, MissionKind, ProductionKind, ProductionProgress, Wait } from "./gen/sandtable/v1/staff_pb";
import type { Mission, RailState } from "./store";

/** Tick → "N일차 HH시". One tick is one hour of game time; day 1 starts at tick 0. */
export function clock(tick: number): string {
  const t = Math.max(0, tick);
  const day = Math.floor(t / 24) + 1;
  const hour = t % 24;
  return `${day}일차 ${String(hour).padStart(2, "0")}시`;
}

/** A length of time in the words of the clock: "5일 6시간". One tick is one hour. */
export function span(ticks: number): string {
  const t = Math.max(0, Math.ceil(ticks));
  const [days, hours] = [Math.floor(t / 24), t % 24];
  const parts = [days ? `${days.toLocaleString("ko-KR")}일` : "", hours || !days ? `${hours}시간` : ""];
  return parts.filter(Boolean).join(" ");
}

/** Where they get off, to go before what they do there. */
const ashore = (shores: string[]) => (shores.length ? `${shores[0]}${shores.length > 1 ? ` 외 ${shores.length - 1}곳` : ""}에 ` : "");

/** The final consonant of each digit as it is read: 영, 일, 이, 삼, 사, 오, 육, 칠, 팔, 구. What ends in 0 (십, 백, 천, 만) has one that is not ㄹ too. */
const DIGIT_FINALS = [21, 8, 0, 16, 0, 0, 1, 8, 8, 0];
const RIEUL = 8;

/**
 * The final consonant that a name is read with, by its place in Unicode: 0 is none. What stands in brackets at the end is
 * passed over. Null when how it ends is not known, as with Latin letters.
 */
function finalOf(name: string): number | null {
  const last = name.replace(/(?<=.)\s*\([^()]*\)$/, "").slice(-1);
  if (/[0-9]/.test(last)) return DIGIT_FINALS[Number(last)];
  return /[가-힣]/.test(last) ? (last.charCodeAt(0) - 0xac00) % 28 : null;
}

/** One name, or two with the word between them that the end of the first asks for. */
function both([first, second]: string[]): string {
  if (!second) return first;
  const final = finalOf(first);
  return final === null ? `${first}, ${second}` : `${first}${final ? "과" : "와"} ${second}`;
}

/** A place that something goes to: "로" after a vowel or ㄹ, "으로" after any other consonant. */
export function toward(place: string): string {
  const final = finalOf(place);
  if (final === null) return `${place}(으)로`;
  return `${place}${final && final !== RIEUL ? "으로" : "로"}`;
}

/** What does something: "이" after a consonant, "가" after a vowel. */
export function subject(name: string): string {
  const final = finalOf(name);
  return `${name}${final === null ? "이(가)" : final ? "이" : "가"}`;
}

/** What is spoken of: "은" after a consonant, "는" after a vowel. */
function topic(name: string): string {
  const final = finalOf(name);
  return `${name}${final === null ? "은(는)" : final ? "은" : "는"}`;
}

/** Who something is done with: "과" after a consonant, "와" after a vowel. */
function along(name: string): string {
  const final = finalOf(name);
  return `${name}${final === null ? "과(와)" : final ? "과" : "와"}`;
}

/** What something is done to: "을" after a consonant, "를" after a vowel. */
export function object(name: string): string {
  const final = finalOf(name);
  return `${name}${final === null ? "을(를)" : final ? "을" : "를"}`;
}

/** The warships of others in a fight, as far as they are in sight. */
const warshipsOf = ({ nation, count, others }: Enemies) => (count ? `${nation}${others ? " 등의" : ""} 군함${others ? "" : ` ${count}척`}` : "적 군함");
/** What becomes of warships that were beaten: those `watched` go home, as their fleet has them do, and the player sends the others. */
const mend = (watched: Watched) =>
  ({ all: "적을 피해 쉬고 나서 지키던 자리로 돌아갑니다", some: "바닷길을 지키던 함대의 배는 쉬고 나서 제자리로 돌아가고, 나머지를 고치려면 내 항구 앞바다로 우클릭하세요", none: "고치려면 내 항구 앞바다로 우클릭하세요" })[watched];
/** The first of these names, and how many more there are. */
const some = (names: string[]) => `${names.slice(0, 3).join(", ")}${names.length > 3 ? ` 외 ${names.length - 3}곳` : ""}`;

export const S = {
  openOnPc: "PC의 브라우저에서 열어 주세요. 휴대폰이나 좁은 화면에서는 판을 다루기 어렵습니다.",
  appTitle: "sandtable",

  // Join screen
  playerName: "이름",
  playerNamePlaceholder: "플레이어 이름",
  chooseFaction: "나라 선택",
  join: "참가하기",
  takenByOpponent: "컴퓨터가 맡음",
  takenBy: (name: string) => `${name} 사용 중`,
  /** Free to take, but it is the one of somebody whose connection is lost. */
  seatOf: (name: string) => `끊김 · ${name}`,
  seatOfHint: (name: string) => `${name}의 자리입니다. 연결이 끊겨 비어 있습니다`,
  free: "비어 있음",
  sharedHint: (name: string) => `${subject(name)} 맡은 나라입니다. 청해서 받아 주면 군단을 나눠 맡습니다`,
  askToShare: "함께 맡기",
  /** Who leads what, where three or more lead a nation together. */
  crew: {
    title: "인사",
    close: "닫기",
    open: "누르면 누가 무엇을 맡았는지 봅니다",
    chip: (nation: string, people: number) => `${nation} ${people}명`,
    awayChip: (people: number) => `자리 비움 ${people}`,
    commander: "총사령관",
    acting: "총사령관 대신",
    officer: "인사참모",
    youDeal: "누가 무엇을 맡을지 내가 정합니다.",
    deals: (name: string) => `누가 무엇을 맡을지는 ${subject(name)} 정합니다. 내가 맡은 것은 내가 넘길 수 있습니다.`,
    idle: (names: string[]) => `맡은 것이 없는 사람 ${names.length}명: ${names.join(", ")}.`,
    nothing: "맡은 것이 없습니다.",
    away: (nothing: boolean) => `자리를 비웠습니다. 같은 이름으로 돌아오면 이 자리에 앉습니다.${nothing ? "" : " 맡은 것은 누가 이어받을 때까지 지휘 없이 남습니다."}`,
    loose: (divisions: number) => `무소속 부대 ${divisions}개`,
    appoint: "인사참모로 임명",
    appointHint: "누가 무엇을 맡을지 정하고 함께 맡겠다는 사람을 받는 일을 맡깁니다. 총사령관이 맡은 것도 옮길 수 있습니다.",
    dismiss: "인사참모 해임",
    dismissHint: "누가 무엇을 맡을지 다시 총사령관이 정합니다.",
    take: "모두 거두기",
    takeHint: "이 사람이 맡은 것을 모두 내가 맡습니다. 하던 작전은 그대로 이어집니다.",
    remove: "내보내기",
    keep: "그대로 두기",
    removeHint: "자리를 비웁니다. 다시 들어오려면 함께 맡기를 청해야 합니다.",
    removeAsk: (name: string) => `${object(name)} 내보낼까요?`,
    removeText: (name: string, what: string) => `${what ? `맡았던 ${object(what)} 내가 이어받습니다. ` : ""}${topic(name)} 다시 들어오려면 함께 맡기를 청해야 합니다.`,
    /** What is told when somebody was named, or is not any more. */
    named: (by: string) => `${subject(by)} 나를 인사참모로 임명했습니다. 누가 무엇을 맡을지 정하고 거둘 수 있습니다`,
    dismissed: (by: string) => `${subject(by)} 나를 인사참모에서 해임했습니다`,
    nowNamed: (name: string) => `${subject(name)} 인사참모가 됐습니다. 누가 무엇을 맡을지 정합니다`,
    nowNobody: (name: string) => `${topic(name)} 이제 인사참모가 아닙니다. 누가 무엇을 맡을지는 총사령관이 정합니다`,
    acts: (name: string) => `${subject(name)} 자리를 비워, 돌아올 때까지 내가 총사령관의 일을 합니다: 인사참모 임명과 항복`,
  },
  asking: {
    wait: (name: string) => `${subject(name || "그 나라의 사람")} 받아 주기를 기다립니다`,
    letIn: "함께 맡게 됐습니다. 판을 불러오는 중입니다…",
    stop: "그만두기",
  },
  // The title, which the join screen opens with
  title: {
    about: "지도 위에서 군단과 사단을 지휘해 적을 포위하고 섬멸하는 실시간 전략 게임",
    tutorial: "튜토리얼",
    tutorialHint: "컴퓨터를 상대로 한 판을 하면서, 무엇을 누를지 한 단계씩 따라 합니다.",
    versus: "대전 시작",
    versusHint: "지금 상대를 찾는 사람과 같은 조건에서 바로 겨룹니다. 아무도 없으면 컴퓨터와 시작합니다.",
    /** To one who has not been through the tutorial. */
    versusNew: "처음이면 튜토리얼부터 하세요.",
    /** Somebody else looks for an opponent: nothing else can be played here until they have found one. */
    sought: "상대를 찾는 사람이 있습니다. 대전 시작을 누르면 바로 겨룹니다.",
    custom: "커스텀 플레이",
    customHint: "혼자서도, 친구와도 합니다. 지도와 나라, 제한 시간을 고르고, 빈 나라는 컴퓨터가 맡습니다.",
    wait: "친구 기다리기",
    waitHint: "친구와 하려면 시작하기 전에 친구 기다리기를 누르세요.",
    back: "처음으로",
    /** To one who was picking a match of their own when somebody else opened one. */
    first: (host: string) => `${subject(host)} 먼저 판을 열었습니다. 제한 시간과 빈 나라는 그 판의 것을 따릅니다.`,
    /** `others`: another nation can be picked. */
    gone: (players: string[], others: boolean) => `고르던 나라에는 ${subject(players.join(", "))} 들어갔습니다.${others ? " 다른 나라를 고르세요." : ""}`,
    /** To one whose own nation that is: they led it together. */
    partnerBack: (player: string) => `${subject(player)} 먼저 돌아왔습니다. 내 자리로 돌아가려면 함께 맡기를 누르세요.`,
    /** To one who had picked a nation, when the match turns out to be on another map. `again`: it has no such nation. */
    otherMap: (map: string, again: boolean) => `이 판의 지도는 ${map}입니다.${again ? " 나라를 다시 고르세요." : ""}`,
    /** To one who picks another map for a match of their own: what they had picked before does not go without a word. */
    notThere: "고르던 나라가 이 지도에 없습니다. 다시 고르세요.",
    limitBack: (lasts: string) => `제한 시간은 이 지도의 처음 값(${lasts})으로 돌아갔습니다.`,
    /** Of a match that nobody is in. */
    goOn: "이어서 하기",
    /** To one who was away while the map was changed, and whom a partner took along to another nation. */
    movedSeat: (nation: string) => `지도가 바뀌어 내 자리는 이제 ${nation}입니다. 함께 맡기를 누르면 돌아갑니다.`,
    /** To one who was away for so long that their own place was given away. Of several who came since, it is not known which has it. */
    seatGiven: (came: string[]) => `자리를 비운 사이 ${subject(came.length > 1 ? "다른 사람" : came[0])} 내 자리에 들어왔습니다.`,
    drop: "그만두고 처음으로",
    dropAsk: "하던 판을 그만두시겠습니까?",
    /** Where it was not played in this browser. */
    dropShared: (names: string[]) => `${along(names.join(", "))} 함께 맡은 나라입니다. 그만두면 ${names.join(", ")}도 이어서 할 수 없습니다.`,
    dropOthers: "다른 사람이 하던 판일 수 있습니다. 그만두면 그 사람도 이어서 할 수 없습니다.",
    dropNo: "그대로 둡니다",
    dropping: "그만두는 중…",
    dropFailed: "판을 그만두지 못했습니다. 그사이 다른 사람이 들어왔거나 서버가 답하지 않습니다.",
    /** The name of one who starts alone and has never given one. */
    nobody: (n: number) => `플레이어 ${n}`,
    /** The free nation that was played in this browser. */
    own: "내 자리",
    /** A match nobody has come to yet. */
    map: (map: string, nations: number) => `${map} · 나라 ${nations}곳`,
    /** The match of others: who opened it, on what map, and how it stands. */
    match: (host: string | undefined, map: string, phase: MatchPhase, tick: number) => {
      const ended = phase === MatchPhase.ENDED;
      if (!host) return phase === MatchPhase.LOBBY ? map : `${ended ? "끝난" : "하던"} 판이 있습니다 · ${map} · ${clock(tick)}`;
      return `${subject(host)} 연 판 · ${map} · ${ended ? "끝남" : phase === MatchPhase.LOBBY ? "기다리는 중" : `진행 중(${clock(tick)})`}`;
    },
  },
  versus: {
    looking: "상대를 찾는 중",
    left: (seconds: number) => `다른 사람이 대전 시작을 누르면 바로 시작합니다. ${seconds}초 안에 없으면 컴퓨터와 시작합니다.`,
    /** What is going to be played. */
    what: (map: string, lasts: string) => `${map} · ${lasts}`,
    /** The server is not heard of: for how long it still looks, nobody knows. */
    lost: "연결이 끊겼습니다. 다시 잇는 중입니다.",
    dropped: "연결이 끊겨 상대 찾기를 거두었습니다.",
    now: "바로 컴퓨터와 시작",
    stop: "그만두기",
    found: (who: string) => `상대를 찾았습니다: ${who}`,
    computer: "상대를 찾지 못해 컴퓨터와 시작합니다.",
    /** The title of the tab. */
    foundTitle: "상대를 찾았습니다!",
    computerTitle: "컴퓨터와 시작했습니다",
  },
  /** The corps of a map that was made by a program are named in English there. Those founded in the match are named like this. */
  corpsName: (name: string) => name.replace(/^(\d+)(?:st|nd|rd|th) Corps$/, "제$1군단"),
  /** Nations that have no Korean name in the data, by their key: those of the map that was made by a program. */
  nationNames: { fuzaldhas: "푸잘다스 동맹", madrost: "마드로스트 연방" } as Record<string, string>,
  /** The maps, by the name of their scenario. */
  maps: {
    "north-africa": "북아프리카",
    duel: "대칭 지도",
    europe: "유럽",
    sample: "작은 지도",
    generated: "만든 지도",
    lifeline: "철도 지도",
  } as Record<string, string>,
  map: {
    title: "지도",
    /** What tells them apart, under the name. */
    hints: { "north-africa": "나라 둘, 전선 하나", duel: "나라 둘, 같은 조건", europe: "나라 열" } as Record<string, string>,
    nations: (n: number) => `나라 ${n}곳`,
    hostOnly: "지도는 호스트만 바꿀 수 있습니다",
    /** To everybody in the lobby: the nation may be another one now, and how long it lasts is as the map has it. */
    changed: (map: string, nation: string, lasts: string, shared: boolean) => `지도가 바뀌었습니다: ${map}. 내 나라는 ${nation}입니다. 제한 시간은 ${lasts ? `${lasts}입니다` : "없습니다"}.${shared ? " 맡을 군단은 다시 나누세요." : ""}`,
    /** To the host, when some maps have fewer nations than are led. `shared`: some by several people. */
    tooFew: (nations: number, shared: boolean) => `대기실에 ${shared ? `사람이 앉은 나라가 ${nations}곳` : `${nations}명이`} 있어, 나라가 그보다 적은 지도는 고를 수 없습니다.`,
  },
  move: "옮기기",
  moveHint: (nation: string) => `이 나라로 옮깁니다: ${nation}`,
  loadingMatch: "방 정보를 불러오는 중…",
  matchLoadFailed: "방 정보를 불러오지 못했습니다. 서버가 켜져 있는지 확인하세요.",
  starts: {
    land: "땅",
    factories: "시설",
    divisions: "사단",
    hint: "시작할 때 가진 칸, 생산 시설의 레벨을 모두 더한 것, 사단의 수",
    size: (name: string, land: number, factories: number, divisions: number) =>
      `${name} · 땅 ${land.toLocaleString("ko-KR")}칸 · 생산 시설 ${factories} · 사단 ${divisions}`,
    pick: "지도나 목록에서 나라를 고르세요. 시작할 때의 모습입니다.",
    look: "시작할 때의 모습입니다.",
    loading: "지도를 불러오는 중…",
  },
  nameRequired: "이름을 입력하세요.",
  factionRequired: "나라를 고르세요.",
  // No nation is left to join with
  noRoom: {
    /** `led`: the computer leads some, and a new match would free them. */
    share: (player: string, nation: string, led: boolean, host?: string) => `판이 이미 시작됐습니다. ${subject(player)} 맡은 ${nation}에 함께 맡기를 청하면 지금 들어갈 수 있습니다.${led ? ` 나라를 따로 맡으려면 ${host ? `호스트(${host})` : "호스트"}에게 새 판을 열어 달라고 하세요.` : ""}`,
    /** Several nations are led by people who can let somebody in. */
    shareAny: (led: boolean, host?: string) => `판이 이미 시작됐습니다. 사람이 맡은 나라를 골라 함께 맡기를 청하면 지금 들어갈 수 있습니다.${led ? ` 나라를 따로 맡으려면 ${host ? `호스트(${host})` : "호스트"}에게 새 판을 열어 달라고 하세요.` : ""}`,
    begun: (host?: string) => `판이 이미 시작됐습니다. 빈 나라가 없어 지금은 들어갈 수 없습니다. ${host ? `호스트(${host})` : "호스트"}에게 새 판을 열어 달라고 하세요. 새 판이 열리면 이 화면에서 바로 들어갈 수 있습니다.`,
    ended: (host?: string) => `판이 끝났습니다. 빈 나라가 없어 지금은 들어갈 수 없습니다. ${host ? `호스트(${host})` : "호스트"}에게 다시 하기를 눌러 달라고 하세요. 새 판이 열리면 이 화면에서 바로 들어갈 수 있습니다.`,
    people: "나라마다 사람이 있어 지금은 들어갈 수 없습니다. 누가 나가면 이 화면에서 바로 들어갈 수 있습니다.",
    /** Of those whose seats are the only free ones. */
    away: (names: string[]) => `비어 있는 나라는 연결이 끊긴 ${names.join(", ")}의 자리입니다. 그 사람이 돌아올 수 있으니, 대신 이어서 둘 때에만 앉으세요.`,
    over: "이제 들어갈 수 있습니다. 나라를 고르세요.",
  },

  // Lobby
  lobbyHeading: "대기실",
  lobbyWaiting: "호스트가 판을 시작하기를 기다리는 중입니다.",
  lobbyFills: "시작하면 빈 나라는 컴퓨터가 맡습니다. 나라를 따로 맡을 사람은 시작하기 전에 들어와야 합니다.",
  lobbyHostHint: "모두 모이면 시작하세요.",
  /** What the host sends to a friend. */
  invite: {
    title: "친구에게 보낼 주소",
    copy: "복사",
    copied: "복사됨",
    byHand: "직접 복사하세요",
    home: "같은 공유기에 있는 사람만 열 수 있습니다. 밖의 친구에게는 터널로 낸 주소를 보내세요. ",
    local: (host: string) => `지금 연 주소(${host})는 이 컴퓨터에서만 열립니다. 친구에게는 터널로 낸 주소를 보내세요. `,
    how: "주소 내는 법",
  },
  /** The program that leads a nation no person took (docs/opponents.md). */
  opponent: "컴퓨터",
  opponents: (n: number) => `컴퓨터 ${n}`,
  opponentsHint: (names: string) => `사람이 없는 나라를 컴퓨터가 맡습니다: ${names}`,
  fillWithOpponents: "빈 나라는 컴퓨터가 맡는다",
  fillWithOpponentsHint: "시작할 때 비어 있는 나라를 컴퓨터가 이끕니다. 시작한 뒤에는 바꿀 수 없고, 컴퓨터가 맡은 나라에는 들어갈 수 없습니다.",
  start: "시작",
  // The first match, followed along (guide.ts). The names and keys are those of the buttons.
  guide: {
    title: "첫 판 따라 하기",
    offerHint: "판이 시작되면 무엇을 누를지 한 단계씩 알려 줍니다. 이 브라우저에서만 보이고, 언제든 건너뛸 수 있습니다.",
    parts: ["군단 고르기", "섬멸 찍기", "작전 실행"],
    count: (sent: number, all: number) => `준비한 군단 ${sent}/${all}`,
    pick: "군단은 사단 여럿을 묶은 부대이고, 명령은 군단에 내립니다. 화면 아래에서 빛나는 카드 하나를 클릭하세요.",
    /** After that: whether the match waits for the player. */
    waits: "판은 멈춰 있으니 천천히 하세요.",
    runs: "천천히 읽으려면 Space로 판을 멈출 수 있습니다.",
    pickNext: "이 군단은 됐습니다. 군단 하나로는 힘이 모자라니 나머지도 똑같이 하세요. 아래에서 빛나는 카드를 클릭하세요.",
    tool: (): string => `섬멸은 적의 땅으로 쳐들어가 그곳의 사단을 없애라는 명령입니다. 아래의 “${S.tool.destroy}”(${S.toolKeys.destroy})을 누르세요.`,
    target: (enemy: string) => `지도에서 ${enemy}의 땅을 클릭하세요. 어디를 클릭해도 거기서 이어진 땅 전체가 목표가 됩니다. 지도는 방향키나 WASD로 움직입니다.`,
    clear: (mission: MissionKind): string => (mission === MissionKind.SWEEP
      ? "내 땅을 클릭해서 섬멸이 아니라 소탕이 됐습니다. 소탕은 적을 에워싼 다음에 씁니다."
      : mission === MissionKind.FRONT ? "먼저 맡은 전선이 있습니다. 전선은 국경이나 해안이 남아 있는 동안 끝나지 않아, 뒤에 찍은 섬멸은 시작하지 못합니다."
      : `먼저 맡은 “${S.mission[mission]}” 때문에 섬멸을 시작하지 못합니다.`)
      + ` “${S.cancelOrders}”(${S.runKeys.cancel})로 지우고 적의 땅에 섬멸을 찍으세요.`,
    run: (): string => `명령은 적어 두었지만 군단은 아직 나서지 않았습니다. “${S.attack}”(${S.runKeys.attack})을 누르세요.`,
    found: (): string => "새 군단은 판이 흘러야 만들어집니다. 판이 멈춰 있으면 Space로 흐르게 하세요.",
    done: "모든 군단이 싸우러 갑니다. 길 찾기, 싸움, 회복은 군단이 알아서 합니다.",
    /** `goal`: how full the hubs are to be, in percent, before what waits for that. `piles`: neither of the two is on at all. */
    spends: ({ goal, factories, divisions, piles }: { goal: number; factories: boolean; divisions: boolean; piles: boolean }) => {
      const later = [factories && "생산 시설", divisions && "새 사단"].filter(Boolean).join("과 ");
      const first = "생산품은 잃은 병력을 채우는 데 먼저 쓰이고, ";
      if (piles) return `${first}남는 것은 쌓입니다. 경제 지도의 자동 생산 목록에서 생산 시설 짓기나 사단 창설을 켜면 거기에 쓰입니다.`;
      return first + (later ? `허브의 재고가 ${goal}%까지 찬 뒤에야 ${later}에 쓰입니다. 차례는 경제 지도의 자동 생산 목록에서 바꿉니다.` : "남는 것도 저절로 쓰입니다.");
    },
    change: "명령은 언제든 바꿀 수 있고, 군단을 골라 군단장을 앉히면 신중하게도 공격적으로도 싸웁니다.",
    aim: "시간이 끝날 때 위에 보이는 생산이 많은 쪽이 이깁니다.",
    paused: "지금은 판이 멈춰 있습니다. Space로 다시 시작하세요.",
    skip: "건너뛰기",
    close: "닫기",
  },
  // For one who comes to a match of others that is over
  lobbyOver: "끝난 판입니다.",
  lobbyOverHost: "새 판을 열면 대기실에서 시작합니다.",
  lobbyOverWaiting: "호스트가 새 판을 열면 대기실에서 함께 시작합니다.",
  openNext: "새 판 열기",
  limit: {
    title: "제한 시간",
    minutes: (n: number) => `${n.toLocaleString("ko-KR")}분`,
    none: "없음",
    timed: "배속 2로 잰 길이입니다. 시간이 다 되면 가진 생산 시설의 생산이 많은 쪽이 이깁니다.",
    endless: "항복하거나 무너질 때까지 합니다. 다른 나라의 생산은 보이지 않습니다.",
    hostOnly: "제한 시간은 호스트만 고릅니다",
  },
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
  remaining: "남은 시간",
  remainingHint: "시간이 다 되면 그 순간 가진 생산 시설의 생산이 많은 쪽이 이깁니다",
  aim: "시간이 끝날 때 가진 생산 시설의 생산이 많은 쪽이 이깁니다. 멈춘 시설도 셉니다",
  scoreHint: (names: string, books: string) =>
    `${names} — 가진 생산 시설이 모두 돌 때 한 시간에 만드는 양. 시간이 다 되면 많은 쪽이 이깁니다 · ${books}`,
  ended: "끝남",
  endedBy: {
    time: "시간이 다 됨",
    stopped: "호스트가 끝냄",
    last: (name: string) => `${name}만 남음`,
    nobody: "남은 나라 없음",
  },
  renew: "새 판",
  renewHint: "이 판을 그만두고 대기실에서 새 판을 엽니다. 한 번 더 묻습니다",
  renewAsk: "새 판을 여시겠습니까?",
  renewText: "지금 판은 여기서 그만두고 이어서 할 수 없습니다.",
  renewOthers: "들어와 있는 사람은 모두 나라를 그대로 잡고 대기실로 돌아가며, 늦게 온 사람도 들어올 수 있습니다.",
  renewWaiting: "기다리던 사람은 대기실에서 들어올 수 있습니다.",
  /** Beside that button. Who it is, nobody knows before they have joined. */
  renewNewcomer: "누군가 들어오려고 기다립니다. 새\u00a0판을 열면 들어올 수 있습니다.",
  /** As `renewNewcomer`, where they can come into this match too. */
  newcomerMayAsk: "누군가 들어오려고 기다립니다. 그 사람이 함께 맡기를 청하면 받아 줄 수 있습니다. 나라를 따로 맡게 하려면 새\u00a0판을 여세요.",
  renewYes: "새 판을 엽니다",
  renewNo: "이 판을 계속합니다",
  surrender: "항복",
  surrenderHint: "판을 포기합니다. 한 번 더 묻습니다",
  surrenderAsk: "항복하시겠습니까?",
  surrenderText: "되돌릴 수 없습니다. 사단이 모두 사라지고 이 판에서 집니다.",
  surrenderYes: "항복합니다",
  surrenderLater: "항복했습니다. 멈춘 판이 다시 흐르면 적용됩니다",
  surrenderNo: "계속 싸웁니다",

  /** Only opponents are left in the match: everybody sees the whole map, and the host may end it. */
  watch: {
    left: "컴퓨터만 남았습니다",
    wait: "호스트가 여기서 끝낼 수 있습니다",
    news: (host: boolean) =>
      `컴퓨터만 남아 이제 전체 지도가 보입니다. 판은 계속 흐릅니다.${host ? " 아래의 여기서 끝내기로 끝낼 수 있습니다." : ""}`,
    pick: "칸을 누르면 그 칸에 있는 부대가 보입니다",
    end: "여기서 끝내기",
    endHint: "판을 지금 끝내고 결과를 봅니다. 한 번 더 묻습니다",
    ask: "여기서 끝내시겠습니까?",
    text: "되돌릴 수 없습니다. 남은 나라 가운데 가진 생산 시설의 생산이 가장 많은 쪽이 이깁니다.",
    yes: "끝냅니다",
    no: "더 지켜봅니다",
  },

  // How far the nations are from surrendering
  nations: {
    title: "나라마다 남은 생산 시설",
    close: "닫기",
    rule: (limit: string) => `처음 가졌던 생산 시설의 ${limit}보다 적어지면 항복합니다.`,
    left: (levels: number) => `항복까지 ${levels}레벨`,
    fallen: "졌습니다",
    chip: "생산 시설",
    more: "100% 이상",
    moreShort: "100%+",
    chipHint: (share: string | null, limit: string, left: number) =>
      `${share ? `처음 가졌던 생산 시설의 ${share}를` : "처음보다 많은 생산 시설을"} 가지고 있습니다 · ${limit}보다 적어지면, 곧 ${left}레벨을 더 잃으면 항복합니다 · 누르면 나라마다 봅니다`,
  },

  // The end of a match
  end: {
    won: "승리",
    lost: "패배",
    draw: "무승부",
    time: "시간이 다 됐습니다. 가진 생산 시설의 생산이 많은 쪽이 이깁니다.",
    /** Some fell before the end: they are not among those compared. */
    timeLeft: "시간이 다 됐습니다. 남은 나라 가운데 가진 생산 시설의 생산이 많은 쪽이 이깁니다.",
    timeDraw: "시간이 다 됐습니다. 가진 생산 시설의 생산이 같습니다.",
    stopped: "호스트가 판을 끝냈습니다. 남은 나라 가운데 가진 생산 시설의 생산이 많은 쪽이 이깁니다.",
    stoppedDraw: "호스트가 판을 끝냈습니다. 남은 나라 가운데 가진 생산 시설의 생산이 가장 많은 쪽이 둘 이상입니다.",
    last: (name: string) => `${name}만 남았습니다.`,
    nobody: "남은 나라가 없습니다.",
    playOn: "나머지 나라가 판을 이어 갑니다.",
    faction: "나라",
    output: "생산",
    outputHint: "끝난 순간 가진 생산 시설이 모두 돌 때 한 시간에 만드는 양",
    losses: "잃은 사단",
    defeat: {
      [DefeatCause.UNSPECIFIED]: "",
      [DefeatCause.SURRENDERED]: "항복",
      [DefeatCause.DESTROYED]: "전멸",
      [DefeatCause.OVERRUN]: "항복",
    } satisfies Record<DefeatCause, string>,
    why: {
      [DefeatCause.UNSPECIFIED]: "",
      [DefeatCause.SURRENDERED]: "항복했습니다.",
      [DefeatCause.DESTROYED]: "땅에 선 사단과 생산 시설이 하나도 남지 않았습니다. 군함과 바다 위의 사단은 세지 않습니다.",
      [DefeatCause.OVERRUN]: "생산 시설을 거의 다 잃고 항복했습니다.",
    } satisfies Record<DefeatCause, string>,
    fell: (name: string, why: string) => `${name} — ${why}`,
    fellMany: (names: string[]) => `나라 ${names.length}곳이 졌습니다 — ${names.join(", ")}.`,
    heir: (name: string, cells: number) => `남은 땅 ${cells}칸이 ${name}에 넘어갔습니다.`,
    inherited: (cells: number) => `남은 땅 ${cells}칸을 넘겨받았습니다.`,
    unclaimed: (cells: number) => `남은 땅 ${cells}칸은 주인이 없습니다.`,
    again: "다시 하기",
    againHint: "같은 지도에서 새 판을 엽니다. 모두 나라를 그대로 잡고 대기실에서 시작합니다",
    waiting: "호스트가 다시 하기를 누르면 새 판이 열립니다.",
    newcomer: "누군가 들어오려고 기다립니다. 다시 하기를 누르면 들어올 수 있습니다.",
    fold: "지도 보기",
    unfold: "결과 보기",
    newMatch: "새 판이 열렸습니다",
    nextOpen: "호스트가 새 판을 열었습니다. 아래는 지난 판의 결과입니다.",
    nextBegun: "새 판이 시작됐습니다. 아래는 지난 판의 결과입니다.",
    toLobby: "닫고 대기실로",
    toMatch: "닫고 새 판으로",
  },

  // The record of the real campaign of 1941, day by day. Nothing of a match.
  history: {
    open: "1941년 독소전의 기록",
    /** The first and the last day are those of the file: history.test.ts compares them. */
    openHint: "1941년 6월 21일부터 10월 6일까지 실제 전쟁에서 부대가 어디에 있었는지, 그날의 상황도에서 읽은 것을 날짜를 넘기며 봅니다. 게임의 판과는 상관이 없습니다.",
    title: "1941년 독소전의 기록",
    notGame: "실제 역사의 기록입니다. 게임의 판이 아닙니다.",
    leave: "첫 화면으로",
    loading: "기록을 불러오는 중…",
    failed: "기록을 불러오지 못했습니다. 새로 고쳐 다시 시도하세요.",
    earlier: "이전",
    earlierHint: "이전 날짜 (,)",
    later: "다음",
    laterHint: "다음 날짜 (.)",
    days: "날짜",
    small: "작은 그림",
    smallHint: "4분의 1 크기의 그림으로 읽어 번호가 덜 믿을 만한 날",
    date: (iso: string) => {
      const [y, m, d] = iso.split("-").map(Number);
      return `${y}년 ${m}월 ${d}일`;
    },
    short: (iso: string) => iso.split("-").slice(1).map(Number).join("/"),
    changed: (before: string, axis: number, soviet: number) => {
      const parts = [axis ? `추축 쪽으로 ${axis}칸` : "", soviet ? `소련 쪽으로 ${soviet}칸` : ""].filter(Boolean);
      return parts.length ? `${before} 뒤로 ${parts.join(", ")} 넘어감` : `${before} 뒤로 넘어간 칸 없음`;
    },
    panel: "설명",
    trust: "이날의 믿을 만한 정도",
    german: "소련 부대는 독일이 그날 본 것입니다. 소련의 기록이 아니어서 틀렸거나 늦었을 수 있습니다.",
    large: "큰 그림으로 읽은 날입니다.",
    quarter: "작은 그림(4분의 1 크기)으로 읽은 날입니다. 소련 부대를 모두 두 번 읽어 번호가 같은 것만 번호를 적었습니다.",
    again: (units: number, number: number) => `표본 ${units}개를 다시 읽어 ${number}개의 번호가 같았습니다${number < units ? "" : "(모두)"}.`,
    /** The sample was taken before the numbers that differ were left out. */
    againFirst: (units: number, number: number) => `번호를 비우기 전의 표본에서는 ${units}개 가운데 ${number}개가 같았습니다.`,
    unreadCount: (n: number) => `번호를 읽지 못한 부대 ${n}개는 "?"로 두었습니다.`,
    error: (km: number) => `자리는 보통 ${km}km쯤, 크게는 20km 남짓 어긋납니다.`,
    cell: "한 칸은 60km쯤이라, 전선에 가까운 칸의 색은 전선과 어긋날 수 있습니다.",
    guessed: "짐작으로 옮긴 것",
    missing: "자료에 없거나 읽지 못해 비운 것",
    legend: "범례",
    line: {
      read: "전선 (상황도에서 읽음)",
      between: "전선 (자료에 없어 이었거나 어림)",
      before: "앞 날짜의 전선",
      ring: "포위된 곳 (점선은 어림)",
    },
    land: { axis: "추축 쪽이 쥔 칸", axisNew: "앞 날짜 뒤로 추축 쪽에 넘어간 칸", soviet: "소련이 쥔 칸", sovietNew: "앞 날짜 뒤로 소련에 넘어간 칸", other: "기록이 다루지 않는 곳" },
    marker: { brigade: "여단 (큰 것은 사단)", quick: "기갑·차량화 (검은 테)", hollow: "일부, 남은 부대, 자료의 물음표, 흐린 번호", unread: "번호를 읽지 못함", listed: "자리가 어림 (점선 테)" },
    zoomHint: "지도를 확대하면 군단과 사단의 번호가 나옵니다. 부대에 커서를 올리면 자세히 봅니다.",
    sources: "출처",
    source: {
      atlas: "Der Feldzug gegen Sowjet-Russland: Band I. Operationen Sommer-Herbst 1941. 독일 육군 참모본부, 1942.",
      credit: "Library of Congress, Geography and Map Division",
      pamphlet: "The German Campaign in Russia: Planning and Operations (1940-1942). Department of the Army Pamphlet No. 20-261a, Washington, March 1955.",
    },
    page: (page: string) => `이날의 장: ${page}`,
    sides: { axis: "추축", soviet: "소련" },
    held: { axis: "추축 쪽이 쥠", soviet: "소련이 쥠", other: "기록이 다루지 않는 곳" },
    nations: { ger: "독일", fin: "핀란드", rou: "루마니아", hun: "헝가리", svk: "슬로바키아", ita: "이탈리아", sov: "소련" } as Record<string, string>,
    kinds: {
      infantry: "보병", armored: "기갑", motorized: "차량화", cavalry: "기병", mountain: "산악", light: "경보병", security: "경비", fortress: "요새",
    } as Record<string, string>,
    sizes: { division: "사단", brigade: "여단" },
    corpsKinds: { P: "기갑", PZ: "기갑", K: "기병", KAV: "기병", M: "차량화", GEB: "산악", SCHN: "쾌속", NORW: "노르웨이 산악" } as Record<string, string>,
    /** The code of a division in the tables: its name on the map, and in full. */
    named: {
      SST: ["토텐코프", "친위 사단 토텐코프"],
      SSR: ["라이히", "친위 사단 라이히"],
      SSL: ["라이프", "친위 부대 라이프슈탄다르테"],
      SSW: ["비킹", "친위 사단 비킹"],
      SSN: ["노르트", "친위 부대 노르트"],
      POL: ["경찰", "경찰 사단"],
      GD: ["대독일", "차량화 연대 대독일"],
      GRD: ["근위", "근위 사단"],
      PZ: ["기갑", "기갑 사단"],
      SCHN: ["쾌속", "쾌속 여단"],
      PASUBIO: ["파수비오", "파수비오 사단"],
      TORINO: ["토리노", "토리노 사단"],
      PROL: ["모스크바", "모스크바 프롤레타리아 차량화 사단"],
      X: ["", "번호가 적히지 않은 부대"],
    } as Record<string, [short: string, long: string]>,
    numbered: (nation: string, number: string, kind: string, size: string) => `${nation} 제${number}${kind}${size}`,
    unnumbered: (nation: string, kind: string, size: string) => `${nation} ${kind}${size} (자료에 번호가 없음)`,
    unread: (nation: string, kind: string, size: string) => `${nation} ${kind}${size} (번호 읽지 못함)`,
    corps: (nation: string, roman: string, kind: string) => `${nation} ${roman ? `제${roman}` : ""}${kind}군단`,
    of: (names: string[]) => `소속: ${names.join(", ")}`,
    label: (label: string) => `자료의 표기: ${label}`,
    placeRead: "자리: 상황도에서 읽음",
    placeGuess: "자리: 어림",
    placeOf: { formation: "자리는 그림에 이름이 적힌 곳입니다. 사령부의 자리가 아닐 수 있습니다." },
    states: {
      part: "부대의 일부",
      remnant: "남은 부대 (큰 손실을 입은 뒤)",
      uncertain: "자료가 물음표를 붙임",
      faint: "글자가 흐려 번호가 틀렸을 수 있음",
      unread: "두 번 읽어 같지 않거나 읽히지 않아 번호를 비움",
      listed: "자리는 어림 (자료에는 수나 번호만 모여 적힘)",
    } as Record<string, string>,
    seen: "독일이 그날 본 것",
    ring: (name: string, side: string) => `${name} (안에 ${side})`,
    ringGuess: "테두리는 어림",
    more: (n: number) => `외 ${n}개`,
  },

  // A match that is over, watched again on the whole map
  replay: {
    open: "다시 보기",
    openHint: "안개 없는 전체 지도에서 이 판을 처음부터 다시 봅니다",
    title: "다시 보기",
    checking: (percent: number) => `판을 다시 돌려 기록과 대조하고 있습니다 · ${percent}%`,
    broken: "다시 돌린 판이 기록과 맞지 않아 보여 드릴 수 없습니다.",
    unheard: "그때의 모습을 받지 못했습니다. 다시 청하고 있습니다…",
    first: "처음으로",
    play: "재생",
    pause: "멈춤",
    playHint: "Space",
    bar: "시간",
    of: (now: string, end: string) => `${now} / ${end}`,
    pace: "빠르기",
    /** Before the paces: how much of the match goes by in that time. */
    paceUnit: "1초에",
    paces: ["6시간", "1일", "5일", "20일"],
    paceHint: (what: string) => `1초에 ${what}씩 · + -`,
    leave: "그만 보기",
    leaveHint: "보던 화면으로 돌아갑니다",
    nations: "나라",
    pick: "칸을 누르면 그때 그 칸에 있는 부대가 보입니다",
    cells: (name: string, others: number) => (others ? `${name} 외 ${others}칸` : name),
    empty: "부대가 없습니다",
    condition: (strength: number, maxStrength: number, org: number, maxOrg: number) =>
      `병력 ${strength.toLocaleString("ko-KR")}/${maxStrength.toLocaleString("ko-KR")} · 조직력 ${org}/${maxOrg}`,
    retreating: "후퇴 중",
    level: (what: string, level: number) => `${what} 레벨 ${level}`,
    close: "닫기",
  },

  // What went by at the bottom of the map
  log: {
    title: "지난 알림",
    hint: "지나간 알림을 다시 봅니다",
    missed: (n: number) => `못 보고 지나간 알림 ${n}개`,
    none: "아직 알림이 없습니다",
  },

  // The enemies at sea that are in sight
  enemies: {
    title: "적의 배",
    hint: "보이는 적 군함과 배에 탄 적 사단이 어디에 있는지 봅니다",
    none: "보이는 적의 배가 없습니다",
    units: (ships: number, divisions: number) => [ships && `군함 ${ships}척`, divisions && `배에 탄 사단 ${divisions}개`].filter(Boolean).join(" · "),
    offMine: (land: string) => `내 땅 ${land} 앞바다`,
    near: (land: string, seas: number) => `내 땅 ${land}에서 바다로 ${seas}칸`,
    supply: "내 보급이 배로 지나는 길목",
    hidden: (n: number) => `그 밖에 보이지 않게 된 것 ${n}`,
    lastSeen: (at: string) => `보이지 않음 · 마지막으로 본 곳 ${at}`,
    go: "누르면 그 바다로 갑니다 · 고른 부대는 그대로입니다",
    chase: "쫓기",
    chaseHint: "고른 군함으로 이 적을 쫓습니다 · 바다에서 적을 우클릭하는 것과 같습니다",
    chaseWho: "쫓을 함대를 먼저 고르세요 · 아래에서 함대의 카드를 누른 다음 다시 누릅니다",
    chaseAlone: "사단을 함께 골라 두어 쫓지 않습니다 · 군함만 고른 다음 다시 누르세요",
    chaseGone: "쫓을 적이 보이지 않게 되었거나 물러나는 중입니다",
  },

  // What happened on its own, at the bottom of the map
  notice: {
    lost: (name: string) => `${name} 소멸`,
    lostMany: (n: number) => `사단 ${n}개 소멸`,
    /** Of the enemy. `more`: in how many other places. */
    destroyed: (n: number, at: string, more: number) => `적 사단 ${n}개 섬멸 · ${at}${more ? ` 외 ${more}곳` : ""}`,
    /** In the list only: with those of before, as far as this page saw them. */
    destroyedSoFar: (text: string, all: number) => `${text} · 지금까지 본 섬멸 ${all}개`,
    taken: (what: string, at: string) => `${at}의 ${what} 빼앗김`,
    takenMany: (n: number) => `시설이 있는 ${n}칸 빼앗김`,
    /** The great ones, apart from the rest. */
    takenBig: (what: string, at: string, more: number) => `${at}의 ${what} 빼앗김${more ? ` · 큰 도시 ${more}곳 더` : ""}`,
    /** `step`: 1 of what is on its way, 2 when it is close, 3 when one level is left. */
    brink: (share: string, limit: string, left: number, step: 1 | 2 | 3) => (step === 3
      ? `한 레벨만 더 잃으면 항복 처리됩니다 · 생산 시설이 처음의 ${share} 남음`
      : `${step === 2 ? "곧 항복하게 됩니다 · " : ""}생산 시설이 처음의 ${share}로 줄었습니다 · ${limit}보다 적어지면 항복(앞으로 ${left}레벨)`),
    /** More went by than there is room for. */
    folded: (n: number) => `외 ${n}개`,
    both: (a: string, b: string) => `${a}·${b}`,
    raised: (name: string) => `${name} 창설 완료`,
    raisedMany: (n: number) => `사단 ${n}개 창설 완료`,
    // `n`: how many of the new ones wait, 0 for the one that was told of
    raisedWait: (n: number) => `군단이 바다에 모여 있어 새 사단${n ? ` ${n}개는` : "은"} 함께 건너지 않고 나온 곳에 남습니다. 함께 건너려면 군단을 내 해안으로 우클릭해 모두 모으세요. 새 사단도 거기로 오고, 뭍에서는 조직력도 회복합니다`,
    waiting: (n: number) => `군단이 바다에 모여 있어 사단 ${n}개는 함께 건너지 않고 따로 기다립니다. 함께 건너려면 군단을 내 해안으로 우클릭해 모두 모으세요. 이 사단도 거기로 오고, 뭍에서는 조직력도 회복합니다`,
    /** The same over the map: how to have them come along is said in the list. */
    raisedWaitShort: (n: number) => `군단이 바다에 모여 있어 새 사단${n ? ` ${n}개는` : "은"} 함께 건너지 않습니다 · 할 일은 "지난 알림"에`,
    waitingShort: (n: number) => `군단이 바다에 모여 있어 사단 ${n}개는 함께 건너지 않습니다 · 할 일은 "지난 알림"에`,
    built: (what: string, at: string, level: number) => `${at} ${what} 레벨 ${level} 완공`,
    builtRails: (edges: number) => `철도 ${edges}구간 완공`,
    builtMany: (n: number) => `시설 ${n}곳 완공`,
    ship: (name: string) => `${name} 완성`,
    ships: (n: number) => `군함 ${n}척 완성`,
    lostShip: (name: string) => `${name} 가라앉음`,
    lostShips: (n: number) => `군함 ${n}척 가라앉음`,
    empty: "허브의 재고가 바닥났습니다",
    unmade: (who: string, barren: boolean) => `${who}의 새 사단이 나오지 않습니다 · 거기까지 걸어갈 수 있는 땅에 ${barren ? "재고도 생산 시설도 없습니다" : "사단을 만들 허브가 없습니다"} · 그 해안에 보급 허브를 짓거나 항구를 얻으면 거기서 만듭니다 · 본국에서 만들려면 본국에 있는 군단에 "새 사단 받기"를 누르세요`,
    unmadeShort: (who: string, barren: boolean) => `${who}의 새 사단이 나오지 않습니다 · 거기에 ${barren ? "재고도 생산 시설도" : "사단을 만들 허브가"} 없습니다 · 할 일은 "지난 알림"에`,
    stopped: (at: string) => `${at} 칸이 가득 차 생산 시설이 멈췄습니다`,
    stoppedMany: (n: number) => `칸이 가득 차 생산 시설 ${n}곳이 멈췄습니다`,
  },
  conn: {
    connecting: "연결 중…",
    open: "연결됨",
    closed: "연결 끊김",
  },
  // What happened at sea
  seaNews: {
    sighted: (nation: string, ships: boolean, n: number, at: string) => `${nation} ${ships ? `군함 ${n}척` : `사단 ${n}개`}${ships ? "이" : "가"} ${at} 가까운 바다에 보입니다`,
    /** `advice`: all that can be done about it, that without giving up a port, only how to do so, or nothing that was not said before. */
    sunk: (amount: string, at: string, seas: number, days: number, ports: string[], seen: number, advice: "all" | "ways" | "port" | "") => [
      `바다에서 잃은 보급 ${days > 1 ? `${days}일째, 모두 ` : ""}${amount}`,
      `${at}${seas > 1 ? ` 외 ${seas - 1}곳` : ""}`,
      ports.length ? `${toward(`${ports[0]}${ports.length > 1 ? ` 외 ${ports.length - 1}곳` : ""}`)} 가던 것` : "",
      seen ? `보이는 적 군함 ${seen}척(함대로 우클릭하면 쫓아감)` : "적이 보이지 않음",
      advice === "all" || advice === "ways" ? `지키려면 함대에 ${S.lanes.start}(${S.lanes.key})` : "",
      advice === "all" || advice === "ways" ? `그 바다만 피하려면 경제 지도의 "${S.work.tool.waters}"로 칠하기` : "",
      (advice === "all" || advice === "port") && ports.length ? `${toward(ports[0])} 아예 보내지 않으려면 그 항구를 눌러 "${S.waters.closePort}"` : "",
    ].filter(Boolean).join(" · "),
    /** What stands over the map of it: the rest is in the list. */
    sunkShort: (amount: string, at: string, seas: number, days: number, more: boolean) =>
      `바다에서 잃은 보급 ${days > 1 ? `${days}일째, 모두 ` : ""}${amount} · ${at}${seas > 1 ? ` 외 ${seas - 1}곳` : ""}${more ? ` · 할 일은 "${S.log.title}"에` : ""}`,
    /** The same warships again. */
    times: (text: string, n: number) => `${text} · ${n}번째`,
    arrived: (name: string, n: number, at: string, places: number) => `${name}${n > 1 ? ` 외 ${n - 1}척` : ""} · ${at}${places > 1 ? ` 외 ${places - 1}곳` : ""}에 다 왔습니다`,
    shut: (at: string, first: boolean) => `${at} 항구로 오는 바닷길이 끊겨 보급을 멈췄습니다 · 보급을 잃은 바다에 내 군함을 세우거나 적 군함을 몰아내면 다시 보냅니다${first ? ` · 아예 보내지 않으려면 그 항구의 "${S.waters.closePort}"` : ""}`,
    quay: (at: string) => `${at}에 짓는 항구로 오는 배가 적 군함에 막혀 공사가 멈췄습니다 · 그 바다에 내 군함을 세우거나 적 군함을 몰아내면 이어 짓습니다`,
    /** `foes`: those that are back on their own land, if they are, and of which that was not told yet. */
    lost: (name: string, n: number, at: string, ashore: "" | "home" | "land", foes: { nation: string; count: number }) =>
      `${ashore === "home" && foes.count ? `${foes.nation} 사단 ${foes.count}개가 우리 땅에 내리지 못했습니다 · ` : ""}${name}${n > 1 ? ` 외 ${n - 1}척` : ""} · ${at}에서 ${{ "": "적을 놓쳤습니다 · 하루 안에 다시 보이면", home: "쫓던 적이 제 땅에 내렸습니다 · 하루 안에 바다로 나오면", land: "쫓던 적이 뭍에 내렸습니다 · 하루 안에 바다로 나오면" }[ashore]} 이어서 쫓습니다`,
    weary: (name: string, n: number, at: string) =>
      `${name}${n > 1 ? ` 외 ${n - 1}척` : ""} · 지쳤지만 ${at}의 적을 계속 쫓습니다 · 거두려면 골라서 X`,
    /** `watched`: their fleet has them go home on their own. */
    gaveIn: (name: string, n: number, at: string, watched: Watched) =>
      `${name}${n > 1 ? ` 외 ${n - 1}척` : ""} · ${at}에서 적을 쫓다가 져서 물러납니다 · 쫓기는 끝났습니다 · ${mend(watched)}`,
    /** Some of those that chase, or go with a `convoy`, while so many are `left` to go on. */
    dropped: (name: string, n: number, at: string, { convoy, left, watched }: { convoy: boolean; left: number; watched: Watched }) =>
      `${name}${n > 1 ? ` 외 ${n - 1}척` : ""} · ${at}에서 져서 ${convoy ? "호위" : "쫓기"}에서 빠졌습니다 · 나머지 ${left}척이 이어서 ${convoy ? "지킵니다" : "쫓습니다"} · ${mend(watched)}`,
    /** `watched`: empty where they have no better place to go to. */
    attacked: (name: string, n: number, at: string, foe: Enemies, watched: Watched | "") =>
      `${name}${n > 1 ? ` 외 ${n - 1}척` : ""} · ${at}로 들어온 ${warshipsOf(foe)}에 맞고 있습니다${watched && (watched === "all" ? " · 지면 물러나 쉬었다가 돌아옵니다" : " · 피하려면 내 항구 앞바다로 우클릭하세요")}`,
    /** For the next sea where it goes by the name of this one. */
    beside: "옆 바다",
    /** `to`: the sea they fall back to. `watched`: empty where they mend there. */
    routed: (name: string, n: number, at: string, foe: Enemies, how: Fought, to: string, watched: Watched | "") =>
      `${name}${n > 1 ? ` 외 ${n - 1}척` : ""} · ${{ out: `지키러 나선 ${at}에서 ${warshipsOf(foe)}`, stood: `${at}로 들어온 ${warshipsOf(foe)}`, went: `${at}에서 ${warshipsOf(foe)}` }[how]}에 져서 ${to ? `${to}로 ` : ""}물러납니다${watched && ` · ${mend(watched)}`}`,
    gaveUp: (name: string, n: number, at: string, home: "all" | "some" | "none") =>
      `${name}${n > 1 ? ` 외 ${n - 1}척` : ""} · ${at}에서 하루를 기다려도 칠 적이 바다에 나오지 않아 쫓기를 마쳤습니다 · ${{ all: "지키던 자리로 돌아갑니다", some: "바닷길을 지키던 함대만 제자리로 돌아갑니다", none: "거기 서 있습니다" }[home]}`,
    /** A port won on land whose other ports the player closed. */
    another: (at: string, closed: string[]) => `${at}에 항구를 얻음 · 뱃길을 막은 ${some(closed)} 대신 이제 ${toward(at)} 보급이 갈 수 있습니다 · 보내지 않으려면 그 항구의 "${S.waters.closePort}"`,
    unguarded: (why: BrokenEscort_Reason, at: string, of: { count: number; landing: number; adrift: number; fighting: number; leaving: { count: number; at: string; sea: boolean } | null; places: number; gathered: boolean }) => {
      const { count, landing, adrift, fighting, leaving, places, gathered } = of;
      if (why === BrokenEscort_Reason.LEFT_BEHIND) return `사단 ${count}개가 배를 타지 못해 군함과 함께 가지 못합니다 · ${at} · 건너려면 다시 우클릭하세요`;
      if (why === BrokenEscort_Reason.SHORE_LOST) {
        const halted = count - fighting;
        // They may have landed there and been sent once more: no shore is lost to them.
        if (!halted) return `사단 ${count}개는 이미 적의 칸에 들어가 싸우고 있어 군함과 함께 건너지 않습니다 · 그 칸을 차지할 때까지 칩니다 · 더 건너려면 그 뒤에 다시 우클릭하세요`;
        return [
          `배를 탈 해안이나 거기로 갈 길을 빼앗겨 사단 ${count}개가 군함과 함께 건너지 못합니다`,
          `${halted}개는 ${at}${places > 1 ? ` 외 ${places - 1}곳` : ""}에서 멈췄습니다`,
          fighting ? `${fighting}개는 이미 적의 칸에 들어가 싸웁니다` : "",
          "건너려면 해안을 되찾거나 다른 내 해안이 있을 때 다시 우클릭하세요",
        ].filter(Boolean).join(" · ");
      }
      const cause = why === BrokenEscort_Reason.SENT_AWAY ? "함께 건너던 군함에 다른 명령을 내려"
        : why === BrokenEscort_Reason.NO_WAY ? "군함과 함께 갈 바닷길이 없어져" : "함께 건너던 군함이 지거나 지쳐";
      const out = leaving?.count ?? 0;
      const stopped = count - landing - adrift - fighting - out;
      return [
        `${cause} 호위가 끊겼습니다`,
        landing ? `바다의 사단 ${landing}개는 ${gathered ? "가까운 내" : "가던"} 해안에 내린 다음 멈춥니다` : "",
        adrift ? `사단 ${adrift}개는 바다에 멈췄습니다` : "",
        fighting ? `적의 칸에서 싸우던 사단 ${fighting}개는 그 칸까지 칩니다` : "",
        leaving ? `적의 칸에서 싸우던 사단 ${out}개는 ${toward(leaving.at)} 나와 멈춥니다 · 이어 치려면 그 칸을 다시 우클릭하세요` : "",
        stopped ? `사단 ${stopped}개는 ${landing + adrift + fighting + out ? "" : `${at}${places > 1 ? ` 외 ${places - 1}곳` : ""}에서 `}멈췄습니다` : "",
        (gathered ? 0 : landing) + adrift || leaving?.sea ? "돌아오려면 내 해안을 우클릭하세요" : stopped ? (why === BrokenEscort_Reason.WORN ? "그래도 건너려면 사단만 골라 다시 우클릭하세요" : "그래도 건너려면 다시 우클릭하세요") : "",
      ].filter(Boolean).join(" · ");
    },
    rerouted: (count: number) => `배를 탈 해안이나 거기로 갈 길을 빼앗겨 사단 ${count}개가 다른 길로 돌아갑니다 · 군함과 함께 건너는 것은 그대로입니다`,
    idle: (count: number, at: string, left: boolean) =>
      `사단 ${count}개가 ${at}에${left ? " 남아" : "서"} 명령을 기다립니다 · 바다에서는 조직력이 돌아오지 않습니다 · 내 해안을 우클릭하면 내려서 회복하고, 군함과 함께 골라 건너편을 우클릭하면 함께 건넙니다`,
    crossed: (at: string, home: { fleet: number; sea: string; then: "back" | "keep" | "out" | "wait" }[], stay: number[], loose: boolean) => {
      const names = (fleets: number[]) => fleets.map((n) => S.fleet(n)).join(", ");
      const then = {
        back: (sea: string) => `지키던 ${sea}로 돌아갑니다`,
        keep: (sea: string) => `${sea}를 이어서 지킵니다`,
        out: (sea: string) => `지키러 ${sea}로 나섭니다`,
        wait: (sea: string) => `지키던 ${sea}로 돌아가지 않고 기다립니다: 더 센 적이 있습니다`,
      };
      return [
        `호위한 사단이 ${at}에 모두 내렸습니다`,
        ...home.map((h) => `${S.fleet(h.fleet)}는 ${then[h.then](h.sea)}`),
        home.some((h) => h.then !== "keep") ? "여기를 지키게 하려면 함대로 이 앞바다를 우클릭하세요" : "",
        stay.length ? `${names(stay)}는 앞바다에 서 있습니다 · ${S.lanes.key}를 누르면 여기를 지킵니다` : "",
        loose ? `${home.length || stay.length ? "나머지 " : ""}군함은 앞바다에 서 있습니다` : "",
      ].filter(Boolean).join(" · ");
    },
    /** `whole`: the button of the port is all it takes to open the way. */
    severed: (at: string, whole: boolean) => `${toward(at)} 갈 뱃길이 막은 바다뿐이라 보급을 보내지 않습니다 · ${whole ? `그 항구의 "${S.waters.openPort}"를 누르면` : `경제 지도의 "${S.work.tool.waters}"에서 지우개(E)로 풀면`} 다시 보냅니다`,
    bare: (ports: { name: string; divisions: number }[]) => {
      const some = (of: { name: string }[]) => (of.length > 2 ? `${of[0].name}, ${of[1].name} 외 ${of.length - 2}곳` : both(of.map((p) => p.name)));
      const empty = ports.filter((p) => !p.divisions);
      const where = ports.length > 1 && empty.length === ports.length ? "이 항구들" : empty.length ? some(empty) : "";
      const guarded = ports.length > 1 ? "항구마다 사단이 있습니다" : `${ports[0].name}에 사단 ${ports[0].divisions}개가 있습니다`;
      return `${some(ports)} 앞바다를 지킬 성한 내 군함이 없습니다 · ${where ? `${where}에는 사단도 없습니다 · 군단에 전선(F)을 맡기세요` : guarded}`;
    },
    beaten: (nation: string, ships: boolean, n: number, sunk: number, at: string) =>
      `${nation} ${ships ? `군함 ${n}척을` : `사단 ${n}개를`} ${at}에서 물리쳤습니다${sunk ? ` · ${sunk}${ships ? "척은" : "개는"} 가라앉음` : ""}`,
    turned: (nation: string, n: number, at: string) => `${nation} 사단 ${n}개가 우리 땅에 내리지 못했습니다 · ${at}에서 내 군함과 마주친 뒤 제 땅에 내렸습니다`,
    struck: (who: string, at: string, guard: boolean) =>
      `${subject(who)} ${at}에서 적 군함에 맞고 있습니다${guard ? " · 사단과 함대(Ctrl+카드)를 함께 골라 가던 땅을 우클릭하면 군함이 지키며 건넙니다" : ""}`,
    driven: (who: string) => `${subject(who)} 바다로 물러나 명령을 기다립니다. 항구가 아닌 곳에서 밀려났으면 병력도 많이 잃습니다. 내 해안으로 보내야 조직력이 돌아옵니다`,
    unfit: (who: string, at: string) => `${subject(who)} 조직력이 모자라 ${at}에 내리지 못합니다. 내 해안으로 돌려보내세요`,
    landed: (nation: string, n: number, at: string, places: number, taken: boolean) => `${nation} 사단 ${n}개가 ${at}${places > 1 ? ` 외 ${places - 1}곳` : ""}에 ${taken ? "상륙했습니다" : "상륙하고 있습니다"}`,
    left: (nation: string, n: number, at: string, foes: number): string => (foes
      ? `${at}${n > 1 ? ` 외 ${n - 1}칸` : ""} · ${nation} 사단 ${foes}개가 쥐고 있고, 전선의 사단이 둘러서 있습니다`
      : `${at}에 지키는 이가 보이지 않는 ${nation} 땅 ${n}칸이 남았습니다`) + ` · 전선은 스스로 되찾지 않습니다 · ${S.alarm.retake()}`,
    several: (name: string, n: number) => (n > 1 ? `${name} 외 ${n - 1}개 사단` : name),
  },
  reconnecting: "서버와 연결이 끊겼습니다. 2초마다 다시 연결합니다…",

  // Map modes
  mapMode: "지도",
  modes: { political: "정치", terrain: "지형", economy: "경제" } as Record<"political" | "terrain" | "economy", string>,

  // Panels
  supplyHub: "보급 허브",
  factory: "생산 시설",
  level: (n: number) => `레벨 ${n}`,
  output: (level: number, output: string) => `레벨 ${level} · 시간당 ${output}`,
  stockpile: "재고",
  railTo: (name: string) => `철도 → ${name}`,
  railLoad: (flow: string, capacity: string) => `${flow} / ${capacity}`,
  railState: { open: "", full: "한도까지 참", inward: "교전 칸으로 들어가기만 함", cut: "끊김" } as Record<RailState, string>,
  halted: "교전 중 · 들어오기는 하지만 나가지 못함 · 지키는 사단이 씀",
  factoryHalted: "교전으로 멈춤",
  terrain: "지형",
  impassable: "통행 불가",
  // The sea
  offshore: (shore: string) => `${shore} 앞바다`,
  openSea: "먼바다",
  farOff: (land: string) => `${land} 먼바다`,
  port: "항구",
  unguarded: "지키는 사단 없음",
  portHint: "허브가 바다에 닿아 있습니다. 군함을 만들고 고치며, 바다를 건너는 보급이 드나듭니다. 안쪽의 재고는 먼저 여기로 와서 배에 실립니다. 적 군함이 있는 바다로는 한꺼번에 내보낼 만큼 쌓일 때까지 기다립니다",
  unitsHere: "부대",
  lostHere: "지난 하루에 잃은 보급",
  lostHereHint: "지난 하루에 이 바다에서 적 군함이 가라앉힌 내 보급입니다. 내 군함이 함께 있으면 맞지 않습니다",
  lostTo: "오다 잃은 보급",
  lostToHint: "지난 하루에 이 항구로 오다 바다에서 가라앉은 보급입니다",
  adrift: "바다에서 명령을 기다림 · 조직력은 뭍에서만 돌아옴",
  crossing: "바다를 건너는 중",
  unfit: (name: string) => `조직력이 모자라 ${name}에 내리지 못함 · 내 해안으로 돌아가야 돌아옴`,
  raiding: "지나가는 적의 보급을 가라앉히는 중",
  mending: (port: string) => `${port} 항구에서 고치는 중`,
  damaged: "항구 앞바다에서만 고칩니다",
  weary: "조직력이 모자라 지나는 사단과 보급을 치지 못함 · 내 항구 앞바다에서 쉬어야 함",
  fleet: (n: number) => (n ? `${n}함대` : "함대 없는 군함"),
  fleetKey: (n: number) => `Shift+${n}: 선택 · 군함을 고르고 Ctrl+${n}: 이 함대에 넣기`,
  fleetOption: (n: number) => `${n}함대`,
  newFleet: (n: number) => `${n}함대 만들기`,
  noFleet: "함대 없음",
  noFleetAt: (n: number) => `${n}함대가 없습니다. 군함을 고르고 Ctrl+${n}을 누르면 생깁니다`,
  mixedFleets: "여러 함대",
  assignFleet: "함대",
  assignFleetHint: "고른 군함을 이 함대에 넣습니다(Ctrl+숫자) · 하던 이동은 그대로",
  lanes: {
    start: "바닷길 지키기",
    stop: "지키기 그만",
    key: "V",
    hint: "지금 있는 바다(가는 중이면 가는 곳)를 제자리로 삼아 지킵니다. 둘레의 바다(걸면 지도에 옅게 보임)에서 내 보급이 맞거나 적의 사단이 내 땅에 다가오면 스스로 나서고, 끝나면 돌아옵니다",
    stopHint: "더는 스스로 나서지 않습니다. 하던 이동은 마칩니다. 지킬 바다만 옮기려면 함대를 그 바다로 우클릭합니다",
    on: (sea: string) => `지키는 중 · ${sea}`,
    bound: (sea: string) => `지키러 가는 중 · ${sea}`,
    out: (sea: string) => `${sea}로 나섬`,
    /** `some`: how many of the fleet do so, or 0 for all of it. */
    chasing: (sea: string, ticks: number, some: number, wait: { beaten: boolean; ticks: number } | null) =>
      [
        wait ? `${wait.beaten ? "물리침" : "놓침"} · ${wait.ticks ? `${span(wait.ticks)} 안에 ` : ""}다시 보이면 ${some ? `${some}척이 ` : ""}쫓음` : `${some ? `${some}척이 ` : ""}쫓는 중`,
        ticks && !wait ? `${sea}까지 ${span(ticks)}` : sea,
      ].join(" · "),
    chasePreview: (nation: string, ships: number, divisions: number, ticks: number) => `${nation} ${S.enemies.units(ships, divisions)} 쫓기 · ${span(ticks)}`,
    foes: "적",
    empty: (sea: string) => `지키던 ${sea}는 그동안 비어 있음`,
    moved: (fleet: string, sea: string) => `${fleet}가 지키는 자리를 ${sea}로 옮깁니다`,
    calledOff: (fleet: string) => `${fleet}의 배가 지키던 자리로 돌아가 이어서 지킵니다 · 지키기도 그만두려면 X를 한 번 더`,
    /** `n`: with how many divisions, or 0 where there is no room for it. `ticks`: until the last is there, and they leave. */
    gathering: (n: number, at: string, ticks: number) => (n ? `사단 ${n}개와 모이는 중 · ${at} · 떠나기까지 ${span(ticks)}` : `모이는 중 · ${at} · ${span(ticks)}`),
    escorting: (n: number, to: string, ticks: number) => (n ? `사단 ${n}개 호위 중 · ${to}까지 ${span(ticks)}` : `호위 중 · ${to} · ${span(ticks)}`),
    /** The same once all of them are at the shore, and still fight for it. */
    storming: (n: number, to: string) => (n ? `사단 ${n}개 호위 중 · ${to}에 내리려고 싸우는 중` : `내리려고 싸우는 중 · ${to}`),
    /** Divisions at sea that fell back from the shore, or 0 where there is no room for how many. */
    drivenBack: (n: number) => (n ? `밀려난 사단 ${n}개 곁에서 기다림 · 그 사단을 골라 내 해안이나 가던 해안으로 우클릭하세요` : "밀려난 사단 곁에서 기다림"),
    resting: "쉬는 중",
    returning: "지쳐서 돌아가는 중",
    /** Home is not safe: worn, it goes to rest off another port, or rests there. */
    toRest: (sea: string) => `지쳐서 ${sea}로 쉬러 가는 중`,
    restingAt: (sea: string) => `${sea}에서 쉬는 중`,
    aside: "지쳐서 적을 피해 비키는 중",
    /** Its ships are not all at the same. */
    scattered: "모두 지쳐서 흩어져 있음",
    spent: "멈춤: 지쳤음",
    outmatched: (sea: string, others: number) => `지키는 중 · ${sea}${others ? ` 외 ${others}곳` : ""}의 적이 더 셈`,
    shutOut: "멈춤: 돌아갈 길에 더 센 적",
    /** Worn warships of a fleet that wait for an enemy to leave the way home. */
    outside: (name: string, others: number, at: string) => `${name}${others ? ` 외 ${others}척이` : "가"} 지쳐서 ${at}에서 기다림 · 제자리 둘레나 돌아갈 길에서 적 군함을 봄 · 여기서는 회복하지 못함`,
    outsideShort: "길이 막혀 밖에서 기다림",
    /** Fit ones that do not go home one by one, while others of the fleet are there or on the way. */
    apart: (name: string, others: number, at: string) => `${name}${others ? ` 외 ${others}척이` : "가"} ${at}에서 기다림 · 제자리 둘레나 돌아갈 길의 적이 더 셈`,
    apartShort: "일부가 밖에서 기다림",
    toldApart: (name: string, others: number, at: string) =>
      `${name}${others ? ` 외 ${others}척이` : "가"} 제자리로 돌아가지 않고 ${at}에서 기다립니다 · 제자리 둘레나 돌아갈 길의 적 군함이 더 셉니다 · 그래도 보내려면 함대를 통째로 골라 보내세요`,
    /** Worn warships at a home that is by no port, while the rest of the fleet goes on, or mends elsewhere. */
    stranded: (name: string, others: number, at: string) => `${name}${others ? ` 외 ${others}척이` : "가"} 지쳐서 제자리 ${at}에 서 있음 · 항구 앞바다가 아니라 회복하지 못함`,
    strandedShort: "지친 배가 회복하지 못함",
    toldStranded: (name: string, others: number, at: string) =>
      `${name}${others ? ` 외 ${others}척이` : "가"} 지쳐서 제자리 ${at}에 멈췄습니다 · 항구 앞바다가 아니라 회복하지 못합니다 · 내 항구 앞바다로 보내면 쉬고 돌아옵니다`,
    toldOutside: (name: string, others: number, at: string) =>
      `${name}${others ? ` 외 ${others}척이` : "가"} 지쳐서 ${at}에서 기다립니다 · 제자리 둘레나 돌아갈 길에서 적 군함을 봤습니다 · 여기서는 회복하지 못합니다 · 다른 내 항구 앞바다로 보내면 거기서 쉽니다`,
    toldOutmatched: (fleet: string, sea: string) => `${sea}의 적 군함이 더 세서 ${fleet}가 나서지 않습니다 · 군함을 더 넣으면 다시 견줍니다`,
    toldShutOut: (fleet: string) => `더 센 적 군함이 막고 있어 ${fleet}가 제자리로 돌아가지 못합니다 · 군함을 더 넣거나 다른 바다로 보내세요`,
    toldSpent: (fleet: string) => `${fleet}가 지쳐서 지키기를 멈췄습니다 · 내 항구 앞바다로 보내면 쉬고 나서 다시 지킵니다`,
    whole: "함대를 통째로 골라야 지키기를 걸 수 있습니다",
    lost: (near: number, beyond: number) =>
      (near || beyond ? `지난 하루 이 둘레에서 잃은 보급 ${Math.ceil(near).toLocaleString("ko-KR")} · 범위 밖 ${Math.ceil(beyond).toLocaleString("ko-KR")}` : "지난 하루 바다에서 잃은 보급 없음"),
    vain: (n: number) => `지난 하루에 나섰다가 빈손으로 돌아옴 ${n}번`,
    /** Before it is told to: what it would keep from there. */
    aim: (lane: { port: string; all: number; within: number; others: number } | null) =>
      `여기서 지키면 밝은 바다까지 나섭니다 · ${!lane ? "지금 바다로 가는 보급은 없습니다"
        : `${toward(lane.port)} 가는 뱃길 ${lane.all}칸 가운데 ${lane.within}칸${lane.others ? ` 외 뱃길 ${lane.others}곳` : ""}`}`,
    dropped: (fleet: string) => `한 척을 거두어 ${fleet}가 바닷길 지키기를 그만둡니다 · 다시 걸려면 함대를 통째로 고르고 V`,
  },
  fleetsSelected: (n: number) => `함대 ${n}`,
  shipCount: (n: number) => `군함 ${n}척`,
  /** On the card of a fleet. */
  wearyShips: (n: number) => `${n}척 지침`,
  /** The same with how many there are, where there is no room for both. */
  wearyOf: (n: number, all: number) => (all > 1 ? `${n}/${all}척 지침` : "지침"),
  fleetOrg: (org: number, weary: number) =>
    `함대의 조직력 ${org}%${weary ? ` · ${weary}척은 조직력이 모자라 지나는 사단과 보급을 치지 못함. 내 항구 앞바다에서 쉬어야 합니다` : ""}`,
  shipsSelected: (n: number) => `군함 ${n}척 선택`,
  hintFleet: "바다를 우클릭하면 거기 서서 지나는 적을 침 · 적을 우클릭하면 쫓음 · Ctrl+카드로 군단과 함께 골라 땅을 우클릭하면 지키며 건넘 · V 바닷길 지키기 · X 취소 · 항구 앞바다에서 고침",
  unitCount: (n: number) => `부대 ${n}`,
  unitsSelected: (n: number) => `부대 ${n}개 선택`,
  /** The way of an order that is about to be given. */
  crossingPreview: (from: string, to: string, ticks: number) => `${from}에서 배를 타고 ${to}에 내림 · ${span(ticks)}`,
  /** Where it goes on to once it is off the ship. */
  onwards: (to: string, ticks: number) => `${to}까지 ${span(ticks)}`,
  someSpent: (n: number) => `조직력이 모자란 사단 ${n}개는 내리지 못함`,
  /** Of a way that only some of them take over the sea. */
  ofThem: (n: number) => `사단 ${n}개는 `,
  /** Where the others land, most of them first. */
  landElsewhere: (at: readonly [name: string, count: number][]) => [
    ...at.slice(0, 2).map(([name, count]) => `${count}개는 ${name}에 내림`),
    ...(at.length > 2 ? [`${at.slice(2).reduce((n, [, count]) => n + count, 0)}개는 다른 ${at.length - 2}곳에 내림`] : []),
  ].join(" · "),
  /** `n`: how many of them, or 0 for all. In the words of `lackPortless`, which the panel shows once they are there. */
  noPortThere: (n: number) => `${n ? `${n}개가 ` : ""}내릴 땅에는 보급이 올 항구가 없음 · 그 해안에 보급 허브를 지으면 배로 옴`,
  /** Only what is in sight is counted; of the seas out of sight it says no more than that they are. */
  shipsOnTheWay: (n: number) => `지나는 바다에 적 군함 ${n}척이 보임`,
  lostOnTheWay: (n: number) => `지난 하루에 보급을 잃은 바다 ${n}칸을 지남`,
  unseenSeas: (n: number) => `보이지 않는 바다 ${n}칸을 지남`,
  tooSpent: (name: string) => `조직력이 모자라 ${name}에 내리지 못함 · 내 해안에서 쉬어야 함`,
  boardingPreview: (from: string, ticks: number) => `${from}에서 배를 타고 바다로 · ${span(ticks)}`,
  landingPreview: (to: string, ticks: number) => `${to}에 내림 · ${span(ticks)}`,
  sailingPreview: (to: string, ticks: number) => `${to}까지 ${span(ticks)}`,
  shipsStay: "군함은 바다로만 갑니다 · Ctrl+카드로 군단과 함께 고르면 지키며 건넙니다",
  /** Of divisions alone that are about to cross a sea where they may be struck. */
  escortHint: "함대 카드를 Ctrl+클릭해 함께 고르면 군함이 지킴",
  /** Of those picked, how many do not go over the sea. */
  restWalk: (n: number, ticks: number) => `나머지 ${n}개는 걸어서 감 · ${span(ticks)}`,
  restStay: (n: number) => `${n}개는 갈 길이 없어 남음`,
  shipsLeft: (names: string) => `물러나는 중이라 두고 갑니다 · ${names}`,
  shipsStayBehind: "군함은 남고 사단만 갑니다",
  /** `gathers`: how long until all are at `from`, or undefined if nobody can tell yet; `ticks`: from there on. */
  escortPreview: (from: string, to: string, gathers: number | undefined, ticks: number) =>
    `${from}에 모두 모이면${gathers === undefined ? "" : `(${span(gathers)})`} 군함과 함께 떠남 · ${to}에 내림(${span(ticks)}${gathers === undefined ? "" : " 더"})`,
  /** How many cannot walk to where the others gather, and go on their own. */
  escortApart: (n: number) => `거기로 걸어갈 수 없는 사단 ${n}개는 군함 없이 따로 떠남`,
  /** How many come to a gathering at sea on their own, and how many of those at sea turn round for it. */
  escortBare: (n: number) => `사단 ${n}개는 모이는 바다까지 군함 없이 배로 감 · 적 군함을 만나면 잃을 수 있음`,
  /** How many lie at sea until the first warship is with them. */
  escortWait: (n: number, ticks: number) => `가장 빠른 군함이 모이는 바다에 닿기까지 ${span(ticks)} · 그동안 사단 ${n}개가 군함 없이 바다에서 기다림`,
  /** How many of those at sea land meanwhile, and how many are as good as there once they have. */
  escortRest: (n: number) => `바다의 사단 ${n}개는 가까운 내 해안에 내려 함께 건널 부대가 모이기를 기다림`,
  escortOnward: (n: number) => `바다의 사단 ${n}개는 함께 건널 부대를 기다리지 않고 가까운 내 해안에 내려 걸어감`,
  escortBack: (n: number) => `사단 ${n}개는 모이는 바다로 되돌아옴`,
  escortWorn: "고른 군함이 모두 지쳐 지키지 못함 · 내 항구 앞바다에서 쉬게 하거나, 사단만 골라 건너세요",
  escortNoWay: "군함이나 사단이 거기로 갈 바닷길이 없습니다",
  standsApart: (at: string) => `군단은 ${at}에 모이고 이 사단은 함께 건너지 않음 · 함께 건너려면 군단을 내 해안으로 우클릭해 모두 모으세요`,
  awaits: "군함과 다른 사단이 다 모이면 함께 건넘 · X로 그만두기",
  noCorpsForShips: "군함은 군단에 넣지 않습니다",
  controller: "통제",
  none: "없음",
  outOfSight: "시야 밖",
  inBattle: "전투 중",
  divisionsHere: "사단",
  unitType: "유형",
  strength: "병력",
  org: "조직력",
  made: "생산",
  spent: "소비",
  perTick: (sign: string, n: string) => `${sign}${n}/시간`,
  stockpileHint: (hubs: string, storage: string, elsewhere: string) =>
    `모든 칸에 쌓인 생산품 · 허브에 ${hubs} / ${storage}, 다른 칸에 ${elsewhere} · 사단의 병력을 채우고, 시설을 짓고, 사단을 만드는 데 그 칸의 것을 쓴다`,
  madeOf: (made: string, potential: string) => (potential === "0" ? `+${made}` : `+${made} / ${potential}`),
  madeHint: (made: string, potential: string, wasted: string) =>
    `지난 한 시간에 만든 생산품 ${made} / 생산 시설이 모두 돌 때 만들 수 있는 양 ${potential} · 칸이 가득 차 만들지 못한 양 ${wasted}`,
  spentHint: (repaired: string, built: string, mustered: string) => `지난 한 시간에 쓴 생산품 · 사단 회복 ${repaired} · 건설 ${built} · 사단 창설 ${mustered}`,
  // The products of a province
  coming: "들어오는 것",
  going: "나가는 것",
  usedHere: "쓰는 것",
  used: (repaired: string, built: string, mustered: string) =>
    [["회복", repaired], ["짓기", built], ["창설", mustered]].filter(([, n]) => n !== "0").map(([what, n]) => `${what} ${n}`).join(" · "),
  usedRate: (what: string) => `${what} /시간`,
  from: (name: string) => `← ${name}`,
  to: (name: string) => `→ ${name}`,
  trafficMoved: (n: string, left: string) => `+${n}/시간 · 남은 ${left}`,
  trafficWaits: (left: string) => `기다림 · 남은 ${left}`,
  trafficGathers: "한꺼번에 보내려고 모으는 중",
  trafficGathersHint: "가는 길에서 적 군함이 보급을 가라앉히므로, 조금씩 보내면 모두 잃음 · 항구에 모아 한꺼번에 보냄 · 지나는 바다에 내 군함을 함께 세우면 모으지 않고 바로 보냄",
  trafficMore: (n: number) => `외 ${n}곳`,
  roadTo: (name: string) => `길 → ${name}`,
  laneTo: (name: string) => `뱃길 → ${name}`,
  trafficLost: (n: string) => `바다에서 −${n}`,
  fullHere: (advice: string) => `칸이 가득 차 생산 시설이 멈춤 · ${advice}`,
  /** What to do about a factory without room. */
  advice: {
    use: "닿는 허브에 자리가 거의 없습니다. 자동 생산 목록의 사단 창설을 켜면 남는 생산품을 씁니다",
    soon: "쌓인 것을 곧 내보냅니다",
    full: "닿는 허브에 자리가 거의 없습니다. 사단 창설이 생산품을 쓰는 대로 다시 돕니다",
    noCorps: "이 땅에는 새 사단을 받을 군단이 없어 생산품이 남습니다. 받는 군단을 여기에 두면 여기서도 사단을 만듭니다",
    carry: "나가는 길 어딘가가 한도까지 찼습니다. 철도를 넓히거나 허브를 늘리면 풀립니다",
    widen: "나가는 길 어딘가가 한도까지 찼습니다. 하루 내내 그러면 자동 생산 목록이 넓힐 철도를 찾습니다",
    unpaid: "나가는 길 어딘가가 한도까지 찼습니다. 자동 생산 목록이 넓힐 철도를 찾았지만 값을 댈 생산품이 모자랍니다",
    walled: "나가는 길 어딘가가 한도까지 찼고, 자동 생산 목록은 더 나를 길을 찾지 못했습니다. 그 칸의 허브를 늘리면 더 쌓아 둡니다",
    cut: "닿는 다른 허브가 없습니다. 길이 끊겼으면 되찾고, 없으면 허브를 지으세요",
    noHub: "이 땅에는 허브가 없어 내보낼 곳이 없습니다. 허브를 지으세요",
    onlyHub: "이 땅에는 내보낼 다른 허브가 없습니다. 허브를 짓거나 늘리세요",
    saving: "여기의 일과 사단이나 전선이 쓸 몫으로 쌓아 두고 있습니다. 쓰는 대로 다시 돕니다",
    rally: "먼저 모으기를 거두면 다시 허브로 나갑니다",
    kept: "먼저 모으는 칸이라 가득 채워 두고 있습니다. 모으기를 거두면 다시 나갑니다",
    gathers: "닿는 허브가 모두 먼저 모으는 칸이라 자동 생산이 그 생산품을 쓰지 않습니다. 모으기를 거두면 씁니다",
    queue: "나라가 한꺼번에 나를 수 있는 만큼을 다 나르고 있어 차례를 기다립니다. 그 칸의 허브를 늘리면 나르지 않고 쌓아 둡니다",
  } satisfies Record<Advice, string>,
  shortHere: (n: number, why: string) => `사단 ${n}개: ${why}`,
  rally: "여기에 먼저 모으기",
  rallyHint: "이 칸을 먼저 채웁니다. 싸우는 사단 다음이고, 거둘 때까지 가득 채워 둡니다. 여기에 직접 시킨 일은 절반을 넘은 것만 쓰고, 자동 생산은 여기서 사단을 만들지도 생산 시설을 짓지도 않습니다. 교전 중에도 들어오지만 그것으로는 모자라니, 싸움이 날 곳에 미리 쌓아 두세요",
  rallyFactory: "생산 시설이 있고 허브가 없는 칸이라, 다 차면 생산 시설이 멈춥니다",
  rallies: "먼저 모으는 칸",
  rallyOff: (name: string) => `${name} · 먼저 모으기를 거둡니다`,
  favor: "회복 먼저",
  favorHint: "이 군단의 사단이 있는 칸에 먼저 보냅니다. 같은 차례 안에서만 앞섭니다: 전선의 칸끼리, 쉬는 칸끼리",
  favorTag: "먼저",
  receive: "새 사단 받기",
  receiveHint: "자동 생산 목록의 사단 창설이 만든 사단을 이 군단에 넣습니다. 이 군단까지 걸어갈 수 있는 곳에서만 만듭니다. 받는 군단이 하나도 없으면 군단 없이 만든 허브에 둡니다",
  receiveTag: "새 사단",
  receiveBlocked: "새 사단 막힘",
  receiveWhy: {
    [ProductionProgress.UNSPECIFIED]: "자동 생산 목록의 사단 창설이 꺼져 있습니다",
    [ProductionProgress.MET]: "군단마다의 수를 채웠습니다",
    [ProductionProgress.WORKING]: "만드는 중입니다",
    [ProductionProgress.SAVING]: "생산품이 모이기를 기다립니다",
    [ProductionProgress.WAITING]: "차례를 기다립니다",
    [ProductionProgress.NO_HUB]: "이 군단까지 걸어갈 수 있는 땅에 사단을 만들 허브가 없습니다",
    [ProductionProgress.GATHERING]: "이 군단까지 걸어갈 수 있는 허브가 모두 먼저 모으는 칸이라 사단을 만들지 않습니다. 하나를 거두면 거기서 만듭니다. 덜 찬 모으는 칸이 더 있으면 그 칸들부터 채운 다음입니다",
    [ProductionProgress.NO_CORPS]: "",
    [ProductionProgress.NO_FRONT]: "",
    [ProductionProgress.CROWDED]: "벌여 둔 일이 많아 기다립니다",
    [ProductionProgress.GIVEN_UP]: "이 군단에 만들던 것을 취소했습니다. 껐다 켜면 다시 받습니다",
    [ProductionProgress.BARREN]: "이 군단까지 걸어갈 수 있는 땅에 재고도 생산 시설도 없습니다",
    [ProductionProgress.IDLE]: "",
  } satisfies Record<ProductionProgress, string>,
  unitStats: "능력",
  statsLine: (attack: number, defense: number, speed: number) =>
    `공격 ${attack} · 방어 ${(defense / 10).toLocaleString("ko-KR")}% · 속도 ${speed}km/시`,
  lack: {
    [Lack.UNSPECIFIED]: "",
    [Lack.EMPTY]: "이 칸에 재고가 없음 · 이어진 땅에도 보낼 것이 남지 않음",
    [Lack.CUT]: "보급 끊김 · 내 허브나 생산 시설과 내 땅으로 이어지지 않음 · 조직력이 돌아오지 않고, 병력은 이 칸에 쌓인 것으로만 채움",
    [Lack.NARROW]: "구간이 좁음 · 오는 길이 하루에 나를 만큼 다 참",
    [Lack.FIGHTING]: "교전 중이라 받지 못함",
    [Lack.COMING]: "보급이 오는 중",
    [Lack.WAITING]: "차례를 기다림 · 나라가 한꺼번에 나를 수 있는 만큼을 다 나르는 중",
    [Lack.RAIDED]: "바닷길 끊김 · 적 군함이 지나는 보급을 가라앉힘 · 보급을 잃은 바다에 내 군함을 세우거나 적을 몰아내면 다시 옴",
    [Lack.FORBIDDEN]: "내가 막은 바다뿐이라 배가 오지 못함 · 경제 지도의 \"바닷길 막기\"에서 풀면 다시 옴",
  } satisfies Record<Lack, string>,
  /** Of a warship: it takes from the port it lies off. */
  lackPort: (port: string) => `${port} 항구에 재고가 없음 · 이어진 땅에도 보낼 것이 남지 않음`,
  /** On land without a port, which the player can give one. */
  lackPortless: {
    building: "보급이 올 항구를 짓는 중 · 다 지어지면 배로 옴",
    paused: "항구가 없어 보급이 오지 못함 · 짓던 보급 허브가 멈춰 있음 · 다 지어지면 배로 옴",
    here: "항구가 없어 보급이 오지 못함 · 이 해안에 보급 허브를 지으면 배로 옴",
    coast: "항구가 없어 보급이 오지 못함 · 이 땅의 해안에 보급 허브를 지으면 배로 옴",
  },
  /** Of a division that cannot rest there. */
  noRest: "그때까지 조직력도 돌아오지 않음",
  cutWhole: "지금은 온전하지만, 싸워서 깎이면 돌아오지 않음",
  unjoined: "내 허브나 생산 시설과 내 땅으로 이어지지 않음",
  /** What there is to do for those that are cut off. */
  remedy: {
    way: "길을 다시 이어야 함",
    needed: "그 땅의 해안에 보급 허브를 지어야 함",
    coming: "보급이 올 항구를 짓는 중",
    /** Some of them can be reached by land, and others only by ship. */
    both: (port: string) => `배로만 닿는 사단: ${port} · 나머지: 길을 다시 이어야 함`,
    /** For the list of divisions, next to that it is cut off. */
    short: { way: "길 잇기", needed: "허브 짓기", coming: "항구 짓는 중" },
  },
  /** Of one that is cut off and too worn to break out. */
  trapped: "조직력이 모자라 스스로 뚫고 나오지 못함 · 밖에서 길을 열어 줘야 함",
  /** Where a division fights in land that is not its own: it draws on the province it came from. */
  lackBehind: {
    sea: "보급 끊김 · 배에서 내려 싸우는 중이고 뒤에 내 땅이 없음",
    lost: (name: string) => `보급 끊김 · 떠나온 칸(${name})을 잃음 · 되찾으면 다시 받음`,
    fighting: (name: string) => `떠나온 칸(${name})도 교전 중이라 받지 못함 · 거기 싸움이 끝나면 다시 받음`,
    cut: (name: string) => `떠나온 칸(${name})의 보급이 끊김 · 내 허브나 생산 시설과 내 땅으로 이어지지 않음`,
    empty: (name: string) => `떠나온 칸(${name})에 재고가 없음 · 이어진 땅에도 보낼 것이 남지 않음`,
    other: (name: string, why: string) => `떠나온 칸(${name})의 재고로 채움 · ${why}`,
  },
  lackLeaving: "적의 칸을 지나는 동안에는 받지 못함",
  /** The same in a word or two, beside what it is doing. */
  lackShort: {
    [Lack.UNSPECIFIED]: "",
    [Lack.EMPTY]: "재고 없음",
    [Lack.CUT]: "보급 끊김",
    [Lack.NARROW]: "구간 좁음",
    [Lack.FIGHTING]: "교전 중",
    [Lack.COMING]: "오는 중",
    [Lack.WAITING]: "차례 기다림",
    [Lack.RAIDED]: "바닷길 끊김",
    [Lack.FORBIDDEN]: "막은 바다",
  } satisfies Record<Lack, string>,
  lackShortBehind: "받지 못함",
  location: "위치",
  destination: "목적지",
  holding: "정지",
  retreating: "후퇴 중",
  attacking: (name: string) => `${name} 안에서 공격 중`,
  attackingThrough: (here: string, to: string) => `${here} 안에서 공격 중 · 이겨야 ${to} 쪽으로 나아감`,
  withdrawing: (from: string, to: string) => `${from}에서 물러나는 중 · 떠날 때까지 공격받음 · ${to} 방향`,
  halt: {
    [Halt.UNSPECIFIED]: () => "",
    [Halt.ORGANIZATION]: (name: string): string => `${name} 앞에서 ${S.wait[Wait.RECOVERING]}`,
    [Halt.OPPOSED]: (name: string) => `${name} 쪽 적이 먼저 나서 길이 막힘 · 열리면 출발`,
  } satisfies Record<Halt, (name: string) => string>,
  /** It waits to recover, but does not where it is cut off: `S.lack` says why. */
  haltCut: (name: string) => `${name} 앞에서 멈춤 · 조직력이 모자라 들어가지 못함`,
  defenders: "방어",
  attackers: "공격",
  armySentIt: (name: string) => `${name} — 군단의 작전으로 싸우는 중입니다. 작전을 중지하거나 아군 칸을 우클릭하세요`,
  // Until the server can hand a fighting division back to its corps (issue #43), the stay order that takes back the queue is an order of the player's own.
  landThenStop: (count: number, shores: string[], home: boolean) => `바다를 건너는 사단 ${count}개는 ${ashore(shores)}내린 다음에 멈춥니다${home ? "" : " · 돌아오려면 내 해안을 우클릭하세요"}`,
  landsFirst: (name: string, count: number, shores: string[], home: boolean) => `${name}${count > 1 ? ` 외 ${count - 1}개` : ""} — 바다를 건너는 중이라, ${ashore(shores)}내린 다음에 명령을 거둡니다${home ? "" : " · 돌아오려면 내 해안을 우클릭하세요"}`,
  noWayOut: (name: string) => `${name} — 물러날 곳이 없어 계속 싸웁니다`,
  selectedCount: (n: number) => `사단 ${n}개 선택`,
  hintSelect: "사단을 클릭하거나 끌어서 고르고, 숫자키로 군단을 선택하세요 · 방향키나 WASD로 지도 이동 · Space 일시정지 · + − 배속",
  hintDivision: "우클릭으로 이동·공격, Shift+우클릭으로 이어 갈 곳 쌓기 · Ctrl+클릭으로 더 고르기 · Ctrl+숫자로 군단에 넣기 · X 명령 취소",
  hintListed: "Shift+X 이 목록의 조직에 내린 명령 모두 취소",
  hintArmy: "작전을 고르거나 우클릭으로 한곳에 모으기·공격(모이면 하던 작전으로) · V 작전 실행 · C 작전 중지 · X 명령 취소 · Ctrl+클릭으로 군단 여럿, 또는 함대를 함께 골라 호위받아 건너기",
  hintArmies: "고른 군단을 모두 우클릭으로 모으기·공격(모이면 하던 작전으로) · V 작전 실행 · C 작전 중지 · X 명령 취소 · 작전을 함께 맡기려면 야전군으로 묶기",
  groupFirst: "전선, 지역 점령, 섬멸을 함께 맡기려면 야전군으로 묶으세요",
  army: "군단",
  post: "자리",
  noArmy: "군단 없음",
  looseAt: (n: number) => `군단 없음 ${n}`,
  pickHere: (n: number) => `이 칸의 내 부대 ${n}개 · 모두 고르기`,
  pickHereHint: "사단은 군단의 카드로 끌거나 Ctrl+숫자로 그 군단에 넣습니다. Shift+클릭하면 지금 고른 것에 더합니다. 지도에서 다른 칸을 Shift+클릭해도 더해집니다",
  assign: "군단 배치",
  assignHint: "고른 사단을 이 군단에 넣습니다. 적지로 걷고 있거나 싸우는 사단은 그 일을 마친 뒤에 합류합니다. Ctrl+숫자로도 됩니다.",
  independentDivision: "군단 없음 (독립 사단)",
  corpsOption: (number: number, name: string) => `${number} · ${name}`,
  newCorps: (number: number) => `${number} · 새 군단 만들기`,
  foundingCorps: "새 군단 (적용 대기)",
  mixedCorps: "여러 소속",
  selectDivisionsFirst: "군단에 넣을 사단을 먼저 고르세요",
  corpsSoon: (n: number) => `${n}번 군단은 판이 흐르면 생깁니다. 멈춘 판이면 이어서 진행한 다음 누르세요`,
  noCorps: (n: number) => `${n}번 군단이 없습니다. 사단을 고르고 Ctrl+${n}을 누르면 새 군단이 생깁니다(가장 앞의 빈 번호)`,
  founds: (n: number) => `새 군단은 ${n}번입니다`,
  nothingToRun: "실행할 작전이 없습니다. 작전을 맡기지 않았거나 이미 실행 중입니다.",
  nothingToStop: "실행 중인 작전이 없습니다.",
  canceled: (names: string) => `${names}의 명령을 모두 취소했습니다`,
  nothingToCancel: (name: string, led: number) =>
    `${name}에 거둘 명령이 없습니다${led ? ` · 사단 ${led}개는 직접 받은 명령을 따르는 중입니다. 멈추려면 그 사단을 골라 X를 누르세요` : ""}`,
  stops: (n: number, max: number) => `이어 갈 곳 ${n} / ${max}`,
  stopsFull: (max: number) => `이어 갈 곳은 ${max}개까지 쌓을 수 있습니다`,
  queueDropped: (names: string[]) =>
    `${subject(names.length > 1 ? `${names[0]} 외 ${names.length - 1}개 사단` : names[0])} 후퇴해 이어 갈 곳을 지웠습니다`,

  // The divisions of a corps
  roster: {
    title: "사단 목록",
    several: (corps: number) => `군단 ${corps}`,
    hint: "클릭으로 고르기 · Ctrl+클릭으로 더하고 빼기 · Shift+클릭으로 거기까지 · 두 번 클릭하면 지도에서 보기 · 다른 군단의 카드로 끌어 옮기기",
    kindHint: "이 종류만 모두 고릅니다. Ctrl+클릭하면 지금 고른 것에 더합니다",
    looseHint: "군단에 들지 않은 사단의 목록",
    fleetHint: "함대를 고릅니다 · 바다를 우클릭하면 함께 가고, 바다의 적을 우클릭하면 쫓아갑니다 · Ctrl+클릭으로 더하기 · 목록에서 군함을 끌어 와 넣기",
    looseShipsHint: "함대에 들지 않은 군함을 고릅니다 · 함대의 카드로 끌어 넣기",
    kind: { infantry: "보병", breakthrough: "돌파", armor: "기갑", warship: "군함" } as Record<string, string | undefined>,
    doing: {
      retreating: "후퇴 중",
      fighting: "싸우는 중",
      moving: "이동 중",
      blocked: "적이 먼저 나섬",
      recovering: "회복 중",
      stranded: "보급 끊김",
      sailing: "건너는 중",
      unfit: "내리지 못함",
      adrift: "바다에서 기다림",
      waiting: "호위를 기다림",
      others: "나머지 사단을 기다림",
      unguarded: "군함 없이 명령을 기다림",
      damaged: "항구 밖에서 상함",
      apart: "따로 기다림",
      holding: "정지",
    } satisfies Record<Doing, string>,
    direct: "직접 명령",
    landing: "내리면 멈춤",
    condition: (strength: number, maxStrength: number, org: number, maxOrg: number) =>
      `병력 ${strength.toLocaleString("ko-KR")} / ${maxStrength.toLocaleString("ko-KR")} · 조직력 ${org.toLocaleString("ko-KR")} / ${maxOrg.toLocaleString("ko-KR")}`,
  },

  // Construction and new divisions
  work: {
    title: "짓기와 차례",
    tools: "짓기",
    tool: { factory: "생산 시설", hub: "허브", rail: "철도", raise: "사단 창설", waters: "바닷길 막기" } satisfies Record<BuildTool, string>,
    toolHint: {
      factory: "아군 칸을 클릭하면 생산 시설을 한 레벨 짓습니다. 누른 채 끌면 지나간 칸에 모두 짓습니다. 다시 누르면 목표가 한 레벨 더 오릅니다.",
      hub: "아군 칸을 클릭하면 보급 허브를 한 레벨 짓습니다. 누른 채 끌면 지나간 칸에 모두 짓습니다. 다시 누르면 목표가 한 레벨 더 오릅니다.",
      rail: "시작할 칸과 끝 칸을 차례로 클릭하거나, 지나갈 칸을 따라 끌면 철도를 놓습니다. Shift를 누른 채 클릭하면 이어서 놓습니다.",
      raise: "밝게 표시한 허브를 클릭하면 유형과 군단을 고릅니다.",
      waters: "바다를 칠하면 내 보급이 그 칸을 피해 갑니다. 사단과 군함은 그대로 지납니다 · Shift를 누른 동안 지우개 · E 브러시와 지우개 바꾸기 · [ ] 크기",
    } satisfies Record<BuildTool, string>,
    cost: {
      factory: (n: string) => `${n}부터`,
      hub: (n: string) => `레벨마다 ${n}`,
      rail: (n: string) => `한 변에 ${n}`,
      raise: (n: string) => `${n}부터`,
    } satisfies Record<Exclude<BuildTool, "waters">, (n: string) => string>,
    // What it is good for
    output: (n: string) => `생산 +${n}`,
    yields: (n: string) => `다 지으면 생산 +${n}`,
    counts: "끝까지 유지하면 점수에 들어감",
    storage: (stock: string) => `저장 +${stock}`,
    capacity: (n: string) => `수송 +${n}/시간`,
    late: "남은 시간 안에 다 못 지음",
    lateHint: "남은 시간 안에 한 레벨도 다 짓지 못합니다.",
    fresh: "병력 100% · 조직력 0",
    fold: "차례를 접거나 펼칩니다",
    up: "차례를 하나 위로",
    down: "차례를 하나 아래로",
    show: "지도에서 보기",
    pause: "멈춤",
    pauseHint: "생산품을 받지 않게 멈춥니다. 지금까지 지은 것은 남습니다",
    resume: "재개",
    resumeHint: "이어서 합니다",
    resumeGathered: "여기 모아 둔 재고를 절반까지 쓰면서 이어서 합니다",
    cancel: "취소",
    cancelBuild: "그만 짓습니다. 지금까지 쓴 것은 시설에 남고, 다시 지으면 이어집니다",
    cancelRaise: "그만 만듭니다. 지금까지 쓴 것은 사라집니다",
    cancelRaiseAsk: "그만 만드시겠습니까?",
    cancelRaiseText: (what: string, spent: string) => `${what}에 쓴 생산품 ${subject(spent)} 사라집니다. 돌려받지 못합니다.`,
    cancelRaiseYes: "그만 만듭니다",
    cancelRaiseNo: "계속 만듭니다",
    paused: "멈춤",
    held: "위의 줄을 기다림",
    heldForStock: "재고가 목표에 차기를 기다림",
    heldToGather: "먼저 모으는 칸 · 더 쌓이면 이어짐",
    heldForGood: "이 칸은 먼저 모으기가 앞섬",
    heldWhileGathering: "먼저 모으는 칸 · 모으기를 거두면 이어짐",
    byList: "자동",
    leftOff: "짓다 만 것 · 다시 지으면 이어집니다",
    leftWhileGathering: "짓다 만 것 · 먼저 모으는 칸 · 모으기를 거두거나 직접 지으면 이어짐",
    notYet: "적용된 뒤에 바꿀 수 있습니다",
    halted: "교전으로 멈춤",
    starting: "차례를 기다림",
    rate: (n: string, ticks: number) => `+${n}/시간 · 약 ${span(ticks)}`,
    progress: (done: string, total: string) => `${done} / ${total}`,
    lack: {
      [Lack.UNSPECIFIED]: "",
      [Lack.EMPTY]: "보낼 재고가 없음",
      [Lack.CUT]: "보급 끊김",
      [Lack.NARROW]: "오는 길이 좁음",
      [Lack.FIGHTING]: "교전으로 멈춤",
      [Lack.COMING]: "보내는 중",
      [Lack.WAITING]: "보낼 차례를 기다림",
      [Lack.RAIDED]: "바닷길이 끊김",
      [Lack.FORBIDDEN]: "내가 막은 바다뿐임",
    } satisfies Record<Lack, string>,
    /** The first port of its land: what it takes comes by ship. */
    lackQuay: {
      [Lack.COMING]: "배로 오는 중",
      [Lack.EMPTY]: "배를 기다림 · 다른 항구에 보낼 재고가 없음",
      [Lack.CUT]: "배를 기다림 · 바다로 이어진 항구가 없음",
      [Lack.NARROW]: "배를 기다림 · 항구까지 오는 길이 좁음",
      [Lack.RAIDED]: "적 군함에 막혀 멈춤 · 내 군함을 세우거나 적을 몰아내면 이어 지음",
      [Lack.FORBIDDEN]: "내가 막은 바다뿐이라 배가 오지 못함 · 바다를 풀면 이어 지음",
    } as Partial<Record<Lack, string>>,
    demolish: (what: string) => `${what} 철거`,
    demolishing: (level: number, ticks: number) => `레벨 ${level}에서 내리는 중 · 약 ${span(ticks)}`,
    cancelRaze: "그만 철거합니다. 이미 내려간 레벨은 돌아오지 않습니다",
    pauseRaze: "철거를 멈춥니다. 들인 시간은 남습니다",
    raze: "철거",
    razeHint: "내 시설과 철도를 없앱니다. 빼앗길 시설을 남기지 않으려는 것입니다",
    razeOne: (what: string, level: number) => `${what} (레벨 ${level})`,
    razeAsk: (what: string) => `${what} · 철거하시겠습니까?`,
    razeText: (level: number, all: number) => `레벨 하나에 ${span(all / level)}, 모두 ${span(all)}이 걸립니다. 돌려받는 것은 없습니다.`,
    razeHub: "레벨이 내려갈 때마다 다 담지 못하는 재고가 사라지고, 허브가 없어지면 거기서 만들던 사단도 사라집니다.",
    razeFactory: (limit: string) => `생산 시설이 처음의 ${limit}보다 적어지면 항복합니다.`,
    razeYes: "철거합니다",
    razeNo: "그대로 둡니다",
    facility: (what: string, at: string, from: number, to: number) => `${at} ${what} ${from} → ${to}`,
    rail: (a: string, b: string, edges: number, level: number) =>
      edges > 1 ? `철도 ${edges}구간 (${a} 쪽) → 레벨 ${level}` : `${a}–${b} 철도 → 레벨 ${level}`,
    raise: (type: string, at: string, army: string) => `${type} · ${at} · ${army}`,
    // The panel of a province
    extend: (what: string, level: number, cost: string) => `${what} ${level}까지 (${cost})`,
    extendHint: "철거하던 것을 그만두고 짓습니다",
    extendStops: "철거 그만",
    highest: (what: string) => `${what} 최고 레벨`,
    raiseTitle: "사단 창설",
    raiseType: "유형",
    raiseArmy: "들어갈 군단",
    raiseCount: "수",
    raiseButton: "창설",
    ship: (n: number, cost: string) => `군함${n > 1 ? ` ${n}척` : ""} 만들기 (${cost})`,
    shipCount: "군함 수",
    shipHint: "이 항구의 앞바다에 나옵니다. 바다를 우클릭해 세우면 거기서 적의 군함, 건너는 사단, 보급을 저절로 칩니다. 군단에는 들어가지 않습니다",
    shipByHand: "군함은 자동 생산 목록이 만들지 않습니다. 항구마다 직접 만듭니다",
    shipJob: (type: string, at: string) => `${type} · ${at} 항구`,
    raiseElsewhere: "사단은 허브가 있는 칸에서 만듭니다",
    raiseAt: (name: string) => `${name}에서 사단을 만듭니다 · 클릭`,
    raiseHint: "허브가 있는 칸에서 만듭니다. 병력 100%, 조직력 0으로 나와 고른 군단에 들어갑니다",
    unitOption: (name: string, cost: string) => `${name} · ${cost}`,
    works: "진행 중",
    raising: "만드는 중",
    // What the hint says while a tool is on
    build: (what: string, at: string, level: number, cost: string) => `${at}에 ${what} 레벨 ${level} · ${cost}`,
    buildMany: (what: string, sites: number, cost: string) => `${what} ${sites}칸 · ${cost}`,
    notHere: "아군이 통제하는 칸에만 지을 수 있습니다",
    noHigher: "이미 가장 높은 레벨입니다",
    /** Beyond the works a side may have: so many of the last ones are not ordered. */
    noRoom: (n: number) => `벌여 둘 수 있는 일이 가득 차 뒤의 ${n}곳은 시키지 않음`,
    railFrom: (name: string) => `${name}에서 시작 · 끝 칸을 클릭하세요 · Esc로 다시 고르기`,
    railway: (edges: number, level: number, cost: string) => `철도 ${edges}구간을 레벨 ${level}로 · ${cost}`,
    noRoute: "아군 땅으로 이어지지 않습니다",
  },

  // The production list: what the products left over go to
  line: {
    title: "자동 생산 목록",
    hint: "생산품이 위의 줄부터 아래로 흐릅니다. 줄의 목표가 차면 남는 것이 다음 줄로 갑니다. 켠 줄은 할 일을 스스로 시킵니다.",
    reset: "처음 차례로",
    resetHint: "줄의 차례를 처음으로 되돌립니다. 켜고 끈 것은 그대로입니다",
    grip: "끌어서 차례를 바꿉니다",
    toggle: (name: string) => `${name} 켜기`,
    turnOn: "켜면 이 줄이 할 일을 스스로 시킵니다",
    turnOff: "끄면 새로 시키지 않습니다. 이미 시킨 일은 취소할 때까지 갑니다",
    name: {
      [ProductionKind.UNSPECIFIED]: "",
      [ProductionKind.FIGHTING]: "싸우는 사단의 회복",
      [ProductionKind.RESTING]: "나머지 사단의 회복",
      [ProductionKind.MANUAL]: "직접 시킨 일",
      [ProductionKind.FRONT]: "전선 채우기",
      [ProductionKind.CONNECT]: "허브 잇기",
      [ProductionKind.RAILS]: "막힌 철도 풀기",
      [ProductionKind.STOCK]: "재고 채우기",
      [ProductionKind.FACTORIES]: "생산 시설 짓기",
      [ProductionKind.RAISE]: "사단 창설",
    } satisfies Record<ProductionKind, string>,
    nameHint: {
      [ProductionKind.UNSPECIFIED]: "",
      [ProductionKind.FIGHTING]: "적과 맞댄 칸의 사단에 먼저 보냅니다. 늘 켜져 있고, 재고를 채우는 동안에도 받습니다",
      [ProductionKind.RESTING]: "나머지 사단의 칸에 보냅니다. 늘 켜져 있고, 재고를 채우는 동안에도 받습니다",
      [ProductionKind.MANUAL]: "짓기와 창설로 하나씩 시킨 일입니다. 끝나거나 취소할 때까지 갑니다",
      [ProductionKind.FRONT]: "전선을 실행 중인 군단의 국경과 맡은 항구에 사단이 모자라면, 가까운 허브에서 보병을 만들어 넣습니다",
      [ProductionKind.CONNECT]: "철도로 이어지지 않은 허브를 가장 싼 길로 다른 허브에 잇습니다. 교전 중인 허브는 싸움이 끝난 다음에 잇습니다",
      [ProductionKind.RAILS]: "길이 좁아 하루 내내 다 보내지 못하는 곳이 있으면, 그 길을 넓히거나 지름길을 놓습니다. 싼 쪽을 고릅니다",
      [ProductionKind.STOCK]: "허브의 재고가 정한 만큼 찰 때까지, 이 아래의 줄은 생산품을 쓰지 않습니다",
      [ProductionKind.FACTORIES]: "생산이 가장 많이 느는 곳부터 생산 시설을 짓습니다. 교전 중이거나 전선에 붙은 칸은 뺍니다",
      [ProductionKind.RAISE]: "새 사단을 받게 한 군단에, 사단이 적은 쪽부터 만들어 넣습니다. 받는 군단이 없으면 군단 없이 허브에 둡니다. 군단마다의 수를 정하지 않으면 끝이 없습니다",
    } satisfies Record<ProductionKind, string>,
    off: "꺼짐",
    offButGoing: "시킨 일은 계속합니다",
    taking: "받는 중",
    waiting: "지금은 차례가 오지 않음",
    pilingUp: "재고가 목표를 조금 더 넘으면 이어짐",
    razing: "철거하는 중",
    unreached: "차례가 오지 않습니다",
    met: "목표를 채움",
    nothingOrdered: "시킨 일 없음",
    progress: {
      [ProductionProgress.UNSPECIFIED]: "곧 시작합니다",
      [ProductionProgress.MET]: "목표를 채움",
      [ProductionProgress.WORKING]: "채우는 중",
      [ProductionProgress.SAVING]: "생산품이 모이기를 기다림",
      [ProductionProgress.WAITING]: "지금은 차례가 오지 않음",
      [ProductionProgress.NO_HUB]: "창설할 허브가 없음",
      [ProductionProgress.GATHERING]: "사단을 만들 허브가 모두 먼저 모으는 칸이라 만들지 않음",
      [ProductionProgress.NO_CORPS]: "사단을 넣을 군단이 없음",
      [ProductionProgress.NO_FRONT]: "전선을 실행 중인 군단이 없음",
      [ProductionProgress.CROWDED]: "벌여 둔 일이 너무 많음",
      [ProductionProgress.GIVEN_UP]: "취소한 것만 남음",
      [ProductionProgress.BARREN]: "철도를 놓을 생산품이 모자람",
      [ProductionProgress.IDLE]: "만든 것을 쌓을 자리가 모자라 더 짓지 않음",
    } satisfies Record<ProductionProgress, string>,
    /** Of the line that widens railways. */
    noWider: "막힌 곳에서 더 나를 길을 찾지 못함",
    /** Of the line that builds factories. */
    gathersWhereToBuild: "생산 시설을 지을 칸이 모두 먼저 모으는 칸이라 짓지 않음",
    /** For the line that fills the front: divisions raised at any hub there is would not get to what is empty. */
    noHubInReach: "빈 칸까지 걸어갈 수 있는 허브가 없음",
    /** For the line that raises divisions, with no corps to receive them. */
    loose: "군단에 넣지 않고 허브에 둡니다(받을 군단은 군단을 고르고 “새 사단 받기”로 켭니다)",
    /** For the lines that raise divisions: waiting brings nothing where they would be raised. */
    nothingToRaise: "사단을 만들 땅에 재고도 생산 시설도 없음",
    /** For the same line: what is empty waits for divisions that retreat or were sent elsewhere. */
    returning: "자리로 돌아올 사단을 기다림",
    /** And for those that are being raised, whatever line they are of. */
    coming: "만들고 있는 사단을 기다림",
    stock: (now: number, goal: number) => `재고 ${now}% / ${goal}%`,
    front: (empty: number, coming: number) => `빈 칸 ${empty} · 만드는 중 ${coming}`,
    connect: (apart: number, coming: number) => `이을 곳 ${apart} · 잇는 중 ${coming}`,
    rails: (full: number, widening: number) => `막힌 철도 ${full} · 푸는 중 ${widening}`,
    raise: (missing: number, coming: number) => `모자라는 사단 ${missing} · 만드는 중 ${coming}`,
    endless: "끝없이 만듭니다",
    ahead: "위의 줄을 막는 철도를 먼저 푸는 중",
    starved: (n: number) => `${n}곳은 하루 넘게 받지 못해 자리를 비켜 줌`,
    withdrawn: (n: number) => `생산품이 닿지 않는 허브 ${n}곳에서 거둠(하루 뒤 다시 봄)`,
    apart: (n: number) => `잇지 못하는 허브 ${n}곳(땅이 이어지지 않거나 너무 멂)`,
    givenUp: (n: number) => `취소한 ${n}곳은 건너뜀(줄을 껐다 켜면 다시 맡음)`,
    works: "이 줄의 일을 펼치거나 접습니다",
    jobs: (n: number) => `일 ${n}개`,
    stockGoal: "얼마까지",
    share: (n: number) => `${n}%`,
    raiseType: "만들 유형",
    perCorps: "군단마다",
    noEnd: "끝없이",
    upTo: (n: number) => `${n}개까지`,
  },

  // Army bar
  armies: "군단과 야전군",
  corpsKey: (n: number) => `숫자키 ${n}: 선택 · 사단을 고르고 Ctrl+${n}: 배치`,
  ownOrders: "독자 명령",
  followsField: "야전군 작전",
  emptyField: "군단을 끌어다 놓으면 편입됩니다",
  groupCorps: (n: number) => `군단 ${n}개로 야전군 생성`,
  fieldStrength: (corps: number, divisions: number) => `군단 ${corps} · 사단 ${divisions}`,
  armyDivisions: (n: number) => `사단 ${n}`,
  noCommander: "군단장 없음 · 균형",
  commander: "군단장",
  /** Before the list: whose it is. With several corps picked it is that of one of them. */
  commanderOf: (corps: string) => `${corps} 군단장`,
  /** What stands over the commanders of one kind in the list, and how many of them have no corps. */
  commanderKind: (stance: Stance, free: number, all: number) => `${S.stances[stance]} · ${free ? `${all}명 중 ${free}명 남음` : `${all}명 모두 앉아 있음`}`,
  /** What everyone of that kind gives: the same for all, so that a name decides nothing. In two lines, or a narrow window cuts it off. */
  commanderGives: (stance: Stance, needs: { minOrg: number; minStrength: number } | undefined, attack: number, defense: number) => [
    ...(needs ? [`조직력 ${needs.minOrg / 10}% · 병력 ${needs.minStrength / 10}%부터 공격에 나섬`] : []),
    [...(attack ? [`공격 ${signed(attack)}%`] : []), ...(defense ? [`방어 ${signed(defense)}%`] : []), S.stanceHints[stance]].join(" · "),
  ],
  commanderShared: (size: number) => `공격과 방어는 사단이 ${size}개를 넘으면 줄어듦`,
  commanderTaken: (name: string, corps: string) => `${name} · ${corps}에서 데려오기`,
  stances: {
    [Stance.UNSPECIFIED]: "",
    [Stance.CAUTIOUS]: "신중",
    [Stance.BALANCED]: "균형",
    [Stance.AGGRESSIVE]: "공격적",
  } satisfies Record<Stance, string>,
  stanceHints: {
    [Stance.UNSPECIFIED]: "",
    [Stance.CAUTIOUS]: "지역 점령에서 접경 칸마다 사단 하나를 남김",
    [Stance.BALANCED]: "지역 점령에 사단 절반을 내보냄",
    [Stance.AGGRESSIVE]: "지역 점령에 사단을 모두 내보냄",
  } satisfies Record<Stance, string>,
  attack: "작전 실행",
  runKeys: { attack: "V", stop: "C", cancel: "X" },
  attackHint: "현재 작전을 시작하거나 재개합니다. 정상 완료하면 예약한 순서대로 이어집니다.",
  stop: "작전 중지",
  stopHint: "명령과 예약을 유지하고 작전에 따른 이동과 공격을 중지합니다.",
  cancelOrders: "명령 취소",
  cancelShipsHint: "고른 군함이 받은 이동을 거둡니다. 쫓거나 호위하던 배는 그것만 그만둡니다. 바닷길을 지키던 함대는 한 척만 거둬도 함대 전체가 지키기를 그만둡니다.",
  cancelOrdersHint: "고른 사단에 직접 내린 명령을 거둡니다. 소속 군단이 있으면 군단 지휘를 따릅니다.",
  cancelArmyHint: "선택한 조직의 명령과 예약을 모두 지웁니다. 하위 부대의 직접 명령은 유지됩니다. 목록에서 사단을 고른 채로는 Shift+X입니다.",
  orders: "작전 목록",
  mission: {
    [MissionKind.UNSPECIFIED]: "명령 없음",
    [MissionKind.FRONT]: "전선",
    [MissionKind.OCCUPY]: "지역 점령",
    [MissionKind.SWEEP]: "포위 지역 소탕",
    [MissionKind.POCKET]: "포위 지역 섬멸",
    [MissionKind.MAINLAND]: "본토 섬멸",
    [MissionKind.BREACHED]: "포위 해제 · 실패",
  } satisfies Record<MissionKind, string>,
  cells: (n: number) => `${n}칸`,
  /** What a front takes on. */
  front: (borders: number, ports: number, coast: number) => [
    ...(borders ? [`국경 ${borders}칸`] : []),
    ...(ports ? [`값진 항구 ${ports}곳`] : []),
    ...(coast ? [`${borders || ports ? "나머지 " : ""}해안 ${coast}칸`] : []),
  ].join(", ") || "남은 곳 없음",
  coverage: (n: number) => n ? `사단 없는 곳 ${n}칸` : "전 구간 배치",
  /** Of the places without a division, those that are ports, by name. */
  emptyPorts: (names: string[]) => (names.length ? `비어 있는 항구: ${names.join(", ")}` : ""),
  /** Ports that the front has nobody in, while other divisions stand there. */
  portsOfOthers: (names: string[]) => (names.length ? `이 군단 밖의 사단만 있는 항구: ${names.join(", ")}` : ""),
  /** The valuable ports of a front, by name, while they are few. */
  portNames: (names: string[]) => (names.length && names.length <= 4 ? ` · 항구는 ${names.join(", ")}` : ""),
  /** What so many divisions come to on a coast without a border, where each port has one first. */
  reaches: (divisions: number, ports: number, coast: number) => {
    const [first, rest] = [Math.min(divisions, ports), Math.min(Math.max(0, divisions - ports), coast)];
    return ` · 사단 ${divisions}개로 ${[first ? `항구 ${first}곳` : "", rest ? `해안 ${rest}칸` : ""].filter(Boolean).join("과 ")}쯤`;
  },
  // Enemies off a coast that a front guards, and what it does about them.
  alarm: {
    short: (coming: number, at: string) => `${at}에 ${coming}개 가는 중`,
    text: (ashore: boolean, foes: number, at: string, there: number, coming: number, lacks: number) => [
      ashore ? `${at}에 내린 적 ${foes}` : `${at} 앞바다에 적 ${foes}`,
      there ? `${there}개가 ${ashore ? "막는 중" : "지킴"}` : "",
      coming ? `${coming}개가 가는 중` : "",
      !there && !coming ? "갈 수 있는 사단이 없음" : lacks ? `${lacks}개 모자람` : "",
    ].filter(Boolean).join(" · "),
    ports: (n: number) => ` · ${n}개는 항구를 지키는 중`,
    /** What a front does not take back, and what does. `open` provinces are left to nobody yet, `under` another corps is at. */
    held: (at: string, open: number, under: number): string => `적이 쥔 땅: ${at}${(open || under) > 1 ? ` 외 ${(open || under) - 1}칸` : ""} · ` +
      (!open ? "다른 군단이 치는 중" : `${under ? `다른 ${under}칸은 이미 다른 군단이 치는 중 · ` : ""}되찾으려면 다른 군단에 ${S.tool.occupy}(${S.toolKeys.occupy})으로 내 땅에서부터 이어서 맡기세요`),
    retake: (): string => `되찾아 지키려면 사단을 고르고 Ctrl+숫자로 다른 군단을 만들어, ${S.tool.occupy}(${S.toolKeys.occupy})으로 그 땅을 내 땅에서부터 이어서 칠하고 실행하세요`,
  },
  /** The same for a front with a coast: what it counts, and how much of the rest of the coast has a division. */
  coastCoverage: (n: number, border: boolean, ports: boolean, held: number, rest: number) => [
    n ? `사단 없는 곳 ${n}칸` : border ? `국경${ports ? "과 맡은 항구" : ""}에 모두 배치` : ports ? "항구에 모두 배치" : "",
    rest ? `그 밖의 해안 ${held}/${rest}칸에 배치` : "",
  ].filter(Boolean).join(" · "),
  coastHint: "생산 시설이나 허브가 크거나 그 땅에 하나뿐인 항구가 값진 항구이고, 사단이 여기에 먼저 섭니다. 국경이 있는 땅에서는 사단의 15%까지만 항구에 서고 나머지는 국경에 섭니다. 적이 오면 값진 항구에 하나씩 남기고, 내린 적을 먼저, 그다음 앞바다의 적을 가까운 사단부터 막습니다.",
  progress: (have: number, total: number) => `${have}/${total}칸 확보`,
  noTasks: "등록된 명령 없음",
  tasksKept: (holder: string) => `넘긴 작전이 있으면 ${subject(holder)} 돌아올 때 이어집니다`,
  pending: "적용 대기",
  waiting: "선행 명령 대기",
  running: "실행 중",
  resumes: "모이면 이어 감",
  meanwhile: "모은 뒤 작전 실행을 기다림",
  // A corps of a field army without operations of its own, on its way
  rejoins: "모이면 야전군으로",
  stays: "모인 자리에 머묾",
  directly: (n: number) => `직접 명령 중 ${n}`,
  directlyHint: "직접 명령을 따르는 사단을 모두 고릅니다. 작전을 중지해도 이 사단들은 받은 명령을 계속합니다. X로 거둡니다.",
  apart: (n: number) => `따로 기다림 ${n}`,
  apartHint: "군단이 모이는 데로 가지 않고 따로 서 있는 사단을 모두 고릅니다. 바다에 모이는 군단은 직접 보낸 사단과, 모으기 시작한 뒤에 나온 사단을 부르지 않습니다. 함께 건너려면 군단을 내 해안으로 우클릭해 모두 모으세요. 이 사단들도 거기로 오고, 뭍에서는 조직력도 회복합니다. 조직력이 찬 사단은 모이는 바다로 우클릭해 바로 보내도 됩니다. 모으지 않고 군함과 함께 건너편으로 보내면 땅에 있는 사단은 군함 없이 따로 건넙니다.",
  // What an organization is at, on its card
  standing: {
    gathering: "모으는 중",
    gathered: "모임",
    sailing: "건너는 중",
    adrift: (n: number) => `바다의 사단 ${n}개가 명령을 기다림 · 조직력은 뭍에서만 돌아오니 내 해안으로 우클릭하세요`,
/** Of the corps, or of so many of its divisions: they gather to cross the sea with warships, and cross it. */
    assembling: (n: number) => `${n ? `${n}개 ` : ""}모이는 중`,
    escorted: (n: number) => `${n ? `${n}개 ` : ""}호위받아 건너는 중`,
    convoy: (text: string) => `군함과 함께 바다를 건넘 · ${text}`,
    overseas: "맡은 땅은 바다 건너",
    overseasText: "대기 · 맡은 땅이 바다 건너에 있음 · 여기 땅을 새로 맡기거나, 거기로 우클릭해 보내세요",
    mooredText: "모두 바다에 있음 · 맡은 작전은 뭍에 있어 바다에서는 잇지 못함 · 군함과 함께 골라 건너편을 우클릭하면 함께 건너고, 내 해안을 우클릭하면 내림",
    gatheredText: "모두 모임 · 실행(V)을 누르면 남은 작전으로",
    stayedText: "모두 모임 · 실행(V)을 누르면 야전군의 작전으로",
    /** Those that are cut off have their own mark on the card: the word is of them only if nobody else recovers. */
    recovering: (n: number, cut: number) => (n || !cut ? `회복 중 ${n}` : "보급 끊김"),
    cut: (n: number) => `! ${n}`,
    cutText: (n: number, remedy: string) => `사단 ${n}개는 보급이 끊김 · 깎인 조직력이 돌아오지 않음 · ${remedy}`,
    leaving: "적 후퇴 중",
    short: {
      [Wait.UNSPECIFIED]: "",
      [Wait.START]: "실행 전",
      [Wait.PAUSED]: "중지됨",
      [Wait.FAILED]: "포위 풀림",
      [Wait.NO_PATH]: "길 막힘",
      [Wait.NO_DIVISIONS]: "나설 사단 없음",
      [Wait.PARTIAL]: "일부 진행",
      [Wait.RECOVERING]: "회복 중",
      [Wait.NO_TARGETS]: "칠 곳 없음",
      [Wait.APART]: "일부 떨어져 있음",
    } satisfies Record<Wait, string>,
  },
  reserved: (n: number, max: number) => `후속 예약 ${n} / ${max}`,
  full: "예약 마감",
  currentOrder: "현재 명령",
  nextOrder: "후속 명령",
  wait: {
    [Wait.UNSPECIFIED]: "",
    [Wait.START]: "작전 실행 대기 · V로 시작",
    [Wait.PAUSED]: "중지됨 · 실행으로 재개",
    [Wait.FAILED]: "포위 해제 · 작전 중지",
    [Wait.NO_PATH]: "대기 · 이동 경로 차단 · 바다 건너라면 먼저 우클릭으로 보내야 함",
    [Wait.NO_DIVISIONS]: "대기 · 가용 사단 없음",
    [Wait.PARTIAL]: "일부 진행 · 나머지 경로 차단",
    [Wait.RECOVERING]: "대기 · 사단 회복 중",
    [Wait.NO_TARGETS]: "대기 · 소탕할 포위 지역 없음",
    [Wait.APART]: "바다에 있거나 바다 건너에 있는 사단은 따라가지 못함 · 우클릭으로 데려와야 함",
  } satisfies Record<Wait, string>,
  /** The way to what an operation is about is barred, and there is one by land. `painted`: the player chose the provinces. */
  noWayByLand: (painted: boolean) => `대기 · 이동 경로 차단 · ${painted ? "내 땅에서 거기까지 가는 길의 적 땅도 이어서 칠해야 함" : "가는 길이 다른 나라의 땅에 막힘"}`,
  queuedBreach: "차례가 오면 작전 중지",
  // What became of operations on their own. `name` is a corps, a field army, or how many of them.
  armyNews: {
    breach: (name: string) => `${name}의 섬멸 실패 · 포위가 풀려 작전을 중지했습니다. 남은 명령은 실행 버튼으로 재개하세요.`,
    sweep: (name: string) => `${name}의 담당 아군 영토를 모두 잃어 소탕 명령이 취소됐습니다.`,
    front: (name: string) => `${name}의 전선이 끝났습니다 · 맡은 국경과 해안이 남지 않았습니다. 다른 땅의 국경으로 옮겨 가지 않습니다.`,
    destroy: (name: string) => `${name}의 섬멸이 끝났습니다 · 대상 땅이 남지 않았습니다. 다른 땅으로 옮겨 가지 않습니다.`,
    resumed: (name: string) => `${name} · 모두 모였습니다. 하던 작전으로 돌아갑니다.`,
    gathered: (name: string, more: boolean) => `${name} · 모두 모였습니다.${more ? " 작전 실행(V)을 누르면 남은 작전으로 돌아갑니다." : ""}`,
    cutOff: (name: string, more: boolean) => `${name} · 갈 길이 없어 모이지 못합니다.${waiting(more)}`,
    repelled: (name: string, more: boolean) => `${name} · 나설 사단이 없어 모이기 전에 멈췄습니다. 회복하면 다시 나섭니다.${waiting(more)}`,
    nobody: (name: string, more: boolean) => `${name} · 모을 사단이 없습니다.${waiting(more)}`,
    stayed: (name: string) => `${name} · 모두 모였습니다. 작전 실행(V)을 누르면 야전군의 작전으로 돌아갑니다.`,
    rejoined: (name: string) => `${name} · 모두 모였습니다. 야전군의 작전으로 돌아갑니다.`,
    moored: (name: string) => `${name} · 바다에 모두 모였습니다. 맡은 작전은 뭍에 있어 바다에서는 잇지 못합니다. 군함과 함께 골라 건너편을 우클릭하면 함께 건너고, 내 해안을 우클릭하면 내립니다.`,
    adrift: (name: string) => `${name} · 사단이 모두 바다에 서서 명령을 기다립니다. 조직력은 뭍에서만 돌아오니 내 해안으로 우클릭하세요.`,
    apart: (name: string) => `${name} · 바다에 있거나 바다 건너에 있어 따라가지 못하는 사단이 있습니다. 우클릭으로 데려오세요.`,
    secured: (name: string) => `${name}의 지역 점령 · 맡은 칸을 모두 확보했습니다. 계속 지킵니다.`,
  } satisfies Record<ArmyEventKind, (name: string, more: boolean) => string>,
  organizations: (corps: number, fields: number) =>
    [corps ? `군단 ${corps}개` : "", fields ? `야전군 ${fields}개` : ""].filter(Boolean).join("와 "),
  unclaimed: "주인 없는 땅",
  everyFront: "전체 국경 전선",
  homeFront: "국경과 해안 전선",
  shoreFront: "해안 전선",
  tools: "작전 명령",
  tool: {
    front: "전선",
    occupy: "지역 점령",
    destroy: "섬멸",
    sector: "구간 조정",
  } satisfies Record<Tool, string>,
  toolKeys: { front: "F", occupy: "G", destroy: "R", sector: "" } satisfies Record<Tool, string>,
  brushSize: "브러시 크기",
  brushSizeHint: "브러시와 지우개의 크기 · [ 작게 · ] 크게",
  brush: "브러시",
  erase: "지우개",
  brushKeys: { erase: "E", hold: "Shift", smaller: "[", larger: "]" },
  brushHint: "칠한 칸을 더합니다 · E로 지우개와 바꾸기",
  nothingToErase: "지울 지역 점령이 없습니다. 먼저 칠하거나 목록에서 고르세요.",
  held: (tool: string, size: string) => `${tool} · ${size}`,
  sizes: ["한 칸", "인접 1칸까지", "인접 2칸까지"],
  hintTool: {
    front: "아군 땅을 클릭하면 이어진 땅의 국경과 항구·해안을, 적의 땅을 클릭하면 그 땅과의 국경만, 바다를 클릭하면 거기에 닿은 내 땅의 해안 전체만 맡습니다.",
    occupy: "지키거나 점령할 땅을 칠하세요 · Shift를 누른 동안 지우개 · E 브러시와 지우개 바꾸기 · [ ] 크기",
    destroy: "아군 칸을 클릭하면 주변 포위 지역을 계속 소탕합니다. 적군 칸은 해당 포위 지역이나 본토를 섬멸합니다.",
    sector: "담당 군단을 고르고 야전군 전선의 아군 칸을 클릭하세요.",
  } satisfies Record<Tool, string>,
  // The seas closed to supplies
  waters: {
    closePort: "뱃길 막기",
    openPort: "뱃길 다시 열기",
    portHint: "이 항구로 오가는 보급을 배로 보내지 않습니다. 바로 앞의 바다를 모두 막는 것과 같습니다 · 사단과 군함은 그대로 지납니다",
    portAsk: (at: string) => `${at}의 뱃길을 막을까요?`,
    portText: (ports: string[]) => `그 앞바다를 지나는 ${toward(some(ports))} 가는 뱃길도 없어집니다. 거기에도 보급이 가지 않습니다.`,
    /** Other ports of the same land take what the closed one does not. */
    portInstead: (ports: string[], shut: string[], fighting: string[]) => `이 땅으로 가는 보급은 이제 ${toward(some(ports))} 갑니다.${shut.length ? ` 지금은 ${shut.length < ports.length ? some(shut) : "거기"}도 바닷길이 끊겨 있습니다.` : ""}${fighting.length ? ` 지금은 ${fighting.length < ports.length ? some(fighting) : "거기"}에서 싸우고 있어, 끝날 때까지 받지 못합니다.` : ""} 이 땅으로 아예 보내지 않으려면 함께 막으세요.`,
    portTextAll: (ports: string[]) => `이 땅의 항구를 모두 막으면 ${toward(some(ports))} 가는 뱃길도 없어집니다.`,
    portOpenAsk: (at: string) => `${at}의 뱃길을 다시 열까요?`,
    portOpenText: (ports: string[]) => `같은 땅의 ${some(ports)}도 막아 두었습니다.`,
    names: some,
    portsOpened: (at: string, ports: string[]) => `${at}의 뱃길을 열어, 앞바다를 함께 쓰는 ${some(ports)}의 뱃길도 열렸습니다`,
    portsClosed: (at: string, ports: string[]) => `${at}의 뱃길을 막아, 앞바다를 함께 쓰는 ${some(ports)}의 뱃길도 막혔습니다`,
    /** In the panel of a port that is closed. */
    portClosed: (instead: string[], held: "shut" | "fighting" | null) => (instead.length ? `뱃길을 막아 둠 · 이 땅으로 가는 보급은 ${toward(some(instead))} 감${held ? { shut: " · 지금은 거기도 바닷길이 끊김", fighting: " · 지금은 거기서 싸우고 있어 받지 못함" }[held] : ""}` : "뱃길을 막아 둠 · 배로 오가는 보급 없음"),
    portYes: "막기",
    portOne: "이 항구만",
    portAll: "이 땅의 항구 모두",
    portNo: "그만두기",
    around: (ports: string[]) => `${toward(some(ports))} 가는 보급은 다른 뱃길로 돌아갑니다`,
    note: "보급이 그 바다를 피해 감",
    label: "막은 바다",
    cells: (n: number) => `${n}칸`,
    open: "막은 바다를 모두 풉니다",
    onlySea: "바다 칸만 칠합니다",
    size: "막을 바다의 붓 크기",
    brushHint: "칠한 바다를 막습니다 · E로 지우개와 바꾸기",
    eraseHint: "막은 바다를 풉니다 · Shift를 누른 동안만 쓰거나 E로 바꾸기",
    painted: (n: number) => (n ? `막은 바다 ${n}칸 · 보급만 피해 갑니다` : "막은 바다가 없습니다"),
    cut: (ports: string[]) => `이대로면 ${toward(some(ports))} 가는 뱃길이 없어집니다`,
    nothing: "풀 바다가 없습니다. 먼저 칠하세요.",
    row: "내 보급",
    closed: "막은 바다 · 피해 감",
    sizes: ["한 칸", "인접 1칸까지", "인접 2칸까지", "인접 4칸까지", "인접 7칸까지"],
  },
  eraseHint: "점령 대상에서 뺄 칸을 지우세요 · Shift를 누른 동안만 쓰거나 E로 바꾸기 · 마지막 칸을 지우면 이 명령만 취소",
  preview: (mission: string, detail: string) => `${mission} · ${detail} · 놓으면 등록 · Esc 취소`,
  already: "같은 명령이 이미 목록의 끝에 있습니다. 하나로 둡니다.",
  /** `fields`: a field army is among them, or a corps of one. */
  sharedFront: (names: string[], cells: number, fields: boolean, on: "border" | "coast" | "both" = "border") =>
    `${names.slice(0, 2).join(", ")}${names.length > 2 ? ` 외 ${names.length - 2}곳` : ""}${{ border: "도 이 국경을", coast: "도 이 해안을", both: "도 이 국경과 해안을" }[on]} 맡고 있습니다(겹치는 곳 ${cells}칸). ${fields
      ? "야전군의 작전을 따르는 군단끼리만 구간을 나누므로 같은 칸에 겹쳐 섭니다. 함께 나누려면 한 야전군에 넣고, 군단에 따로 건 전선은 취소하세요."
      : "군단마다 맡은 곳 전체에 서므로 같은 칸에 겹쳐 섭니다. 구간을 나누려면 야전군으로 묶어 맡기세요."}`,
  /** The same where somebody else leads one of them: a field army is made of what one player leads. */
  sharedWithPartner: (names: string[], cells: number) =>
    `${names.slice(0, 2).join(", ")}${names.length > 2 ? ` 외 ${names.length - 2}곳` : ""}도 같은 곳을 맡아 겹쳐 섭니다(${cells}칸). 나누려면 한 사람이 맡아 야전군으로 묶거나, 지역 점령을 쓰세요.`,
  noPreview: "미리보기를 준비하는 중입니다. 명령은 내릴 수 있습니다.",
  previewFailed: "미리보기를 띄우지 못했습니다. 명령은 내릴 수 있고, 맡은 곳은 계획에 보입니다.",
  emptyOccupation: "마지막 칸을 지우면 지역 점령 명령을 취소합니다.",
  needArmy: "군단이나 야전군을 먼저 고르세요.",
  append: "후속 예약",
  newOrder: "새 명령",
  edit: (i: number) => `${i + 1}번 수정`,
  editAction: "수정",
  editing: "수정 중",
  editHint: "클릭하여 이 명령의 종류나 대상을 수정합니다.",
  persistent: (name: string) => `${name}은 자동으로 종료되지 않는 지속 임무이므로 후속 명령을 예약할 수 없습니다. 목록에서 눌러 고치거나, 명령 취소(X)로 지우고 새로 맡기세요.`,
  /** Neither an occupation nor a sweep can have the front after it: another corps has to do that. */
  behindFront: (kind: MissionKind | null): string => "먼저 맡은 전선은 국경이나 해안이 남아 있는 동안 끝나지 않아, 이 명령은 시작하지 않습니다 · " +
    (kind === MissionKind.OCCUPY ? `전선을 두고 그 땅을 치려면 사단을 고르고 Ctrl+숫자로 다른 군단을 만들어, ${S.tool.occupy}(${S.toolKeys.occupy})을 그 군단에 맡기세요`
      : kind === MissionKind.SWEEP ? "전선을 두고 포위 지역을 소탕하려면 사단을 고르고 Ctrl+숫자로 다른 군단을 만들어, 섬멸(R)을 그 군단에 맡기세요" : "먼저 하려면 X로 모두 지우고 섬멸(R), 전선(F)의 차례로 찍은 뒤 V"),
  appendToOccupation: "지역 점령 뒤에는 다른 명령을 둘 수 없습니다. 지역 점령(G)으로 칠하면 지금의 지역 점령에 칸을 더합니다.",
  createField: "야전군 생성",
  creating: "야전군 생성 대기",
  disbandField: "야전군 해체",
  dissolve: "군단 해체",
  dissolveHint: "고른 군단을 없앱니다. 남은 사단은 군단 없음이 되어 하던 이동과 전투를 이어 갑니다. 다음에 만드는 군단이 이 자리를 다시 씁니다.",
  dissolveAsk: (names: string[]) => (names.length > 1 ? `군단 ${names.length}개를 해체하시겠습니까?` : `${names[0]} · 해체하시겠습니까?`),
  dissolveText: (n: number) => `${n ? `사단 ${n}개가 군단 없음이 됩니다. 하던 이동과 전투는 이어 갑니다. ` : ""}걸어 둔 작전은 없어집니다.`,
  dissolveNo: "그대로 둡니다",
  parent: "소속 야전군",
  independent: "독립 군단",
  sector: "담당 군단",
  sectorAuto: "자동 분배",
  sectorInvalid: "야전군 전선에서 적과 접한 아군 칸이나, 지금 군단이 나눠 맡은 해안 칸을 고르세요.",
  assignment: (name: string, pinned: string) => `현재 담당 · ${name} / 지정 · ${pinned}`,
  unassigned: "미분담",
  legend: "전선과 명령 표시",
  economyLegend: {
    rail: "나르는 철도",
    idle: "쉬는 철도",
    road: "철도 없이 나르는 길과 뱃길",
    full: "한도까지 찬 길",
    cut: "끊긴 철도",
    stock: "허브의 재고 · 10% 아래면 주황",
    pile: "허브가 아닌 칸의 재고",
    rally: "먼저 모으는 칸",
    building: "직접 시킨 일",
    bylist: "자동 생산 목록이 시킨 일",
    razing: "철거하는 일 · 철도는 붉은 점선",
    coming: "고른 칸으로 들어오는 길 · 점선은 기다림",
    going: "고른 칸에서 나가는 길",
    halted: "교전으로 멈춘 허브",
    factory: "생산 시설 · 숫자는 레벨",
    stopped: "칸이 가득 차 멈춘 생산 시설",
    enemy: "상대의 허브",
    closed: "보급이 지나지 않게 막은 바다",
    sunk: "지난 하루에 보급을 잃은 바다",
  },
  currentTarget: "현재 목표",
  nextTarget: "예약 목표",
  unmanned: "사단 미배치",
  restCoast: "나머지 해안",
  pinned: "수동 지정",
  previewTarget: "미리보기",
  // Notifications
  staffBroken: "작전 계산이 멈췄습니다. 군은 받은 길까지만 갑니다. 서버에 맡겨 둔 작전을 비웠으니, 새로고침하면 빈 계획으로 다시 지휘합니다.",
  staffUnstarted: "작전 계산을 시작하지 못했습니다. 군은 받은 길까지만 갑니다. 작전은 서버에 그대로 있으니, 새로고침하면 이어서 지휘합니다.",
  unattended: "자리를 비운 동안 판을 멈췄습니다.",
  // What the other people in the match do (people.ts)
  people: {
    /** Two may have the same name, and a name alone does not say which nation is theirs. */
    who: (name: string, nation: string) => (nation ? `${name}(${nation})` : name),
    paused: (who: string) => `${subject(who)} 판을 멈췄습니다.`,
    lost: (who: string) => `${who}의 연결이 끊겨 판을 멈췄습니다. 기다리거나, 재개를 눌러 이어 갈 수 있습니다.`,
    /** They are not waited for any more: somebody else has their place, or they have taken another. */
    replaced: (who: string) => `${who}의 연결이 끊겨 판을 멈췄습니다. 재개를 누르면 이어집니다.`,
    /** The connection is open: the computer may have frozen, or the line is slow. */
    silent: (who: string) => `${who}의 응답이 없어 판을 멈췄습니다. 기다리거나, 재개를 눌러 이어 갈 수 있습니다.`,
    returned: (who: string) => `${subject(who)} 돌아왔습니다. 재개를 누르면 이어집니다.`,
    /** `missing`: those who are still away. */
    returnedAlone: (who: string, missing: string[]) => `${subject(who)} 돌아왔습니다. 아직 없는 사람: ${missing.join(", ")}. 기다리거나, 재개를 눌러 이어 갈 수 있습니다.`,
    reading: (who: string[]) => `${subject(who.join(", "))} 첫 판 따라 하기를 읽고 있어 판을 멈춰 두었습니다.`,
    /** They are through with it, skipped it, or are not there any more. */
    allRead: "이제 첫 판 따라 하기를 읽는 사람이 없습니다. 재개를 누르면 시작합니다.",
    wasLost: "내 연결이 끊긴 동안 판을 멈췄습니다.",
    resumed: (who: string) => `${subject(who)} 판을 다시 흐르게 했습니다`,
    speed: (who: string, speed: number) => `${subject(who)} 배속을 ${toward(String(speed))} 바꿨습니다`,
    isLost: (who: string) => `${who}의 연결이 끊겼습니다`,
    isSilent: (who: string) => `${who}의 응답이 없습니다`,
    back: (who: string) => `${subject(who)} 돌아왔습니다`,
    left: (who: string) => `${subject(who)} 나갔습니다`,
    joined: (who: string) => `${subject(who)} 들어왔습니다`,
    host: (who: string) => `${subject(who)} 호스트가 됐습니다`,
    hostIsMe: "내가 호스트가 됐습니다. 배속과 새 판을 정할 수 있습니다.",
    opened: (who: string) => `${subject(who)} 새 판을 열어 대기실로 돌아왔습니다.`,
    read: (who: string) => `${subject(who)} 첫 판 따라 하기를 끝냈습니다`,
    reader: "따라 하기",
    gone: "끊김",
    quiet: "응답 없음",
    awayHint: (gone: boolean, shared: boolean) => [
      gone ? "연결이 끊겼습니다. 같은 나라로 다시 들어올 수 있습니다." : "연결은 열려 있지만 몇 초째 아무 소식이 없습니다. 그 사람의 컴퓨터가 멈췄거나 회선이 느린 것일 수 있습니다.",
      shared ? "그동안 판을 이어 가면 그 사람의 군단은 가던 곳까지만 갑니다. 같은 나라의 사람이 이어받을 수 있습니다." : "그동안 판을 이어 가면 그 나라는 지휘하는 사람 없이 남습니다.",
    ].join(" "),
  },
  // A nation that several lead together (docs/party-plan.md)
  charge: {
    holder: "맡은 사람",
    holderHint: "맡은 사람을 바꿉니다. 하던 작전은 그대로 이어집니다.",
    holderFixed: "내가 맡은 것만 넘길 수 있습니다.",
    seat: (name: string, me: boolean, present: boolean) => `${name}${me ? " (나)" : ""}${present ? "" : " · 끊김"}`,
    mixed: "나눠 맡음",
    /** What becomes of the nation that one leaves behind in the lobby. */
    moveHint: (name: string) => `지금 나라는 ${name}에게 맡깁니다.`,
    leads: (name: string) => `${subject(name)} 맡음`,
    corps: (name: string) => `${subject(name)} 맡은 군단입니다`,
    units: (name: string) => `${subject(name)} 맡은 부대입니다`,
    of: (name: string, corps: string) => `${name}의 ${corps}`,
    /** Of corps picked together, `mine` of which are the player's. Short: a line more would change the size of the map. */
    someCorps: (mine: number) => `내 군단 ${mine}개만 따릅니다`,
    someCorpsHint: (name: string) => `${name}의 군단이 섞여 있습니다. 명령은 내 군단에만 갑니다`,
    surrenderShared: (names: string[]) => `${along(names.join(", "))} 함께 맡은 나라입니다.`,
    /** To those who did not do it. */
    surrendered: (name: string) => `${subject(name)} 항복을 정했습니다.`,
    works: (name: string) => `짓기와 생산, 보급은 ${subject(name)} 맡고 있습니다`,
    production: "생산과 보급",
    share: "맡을 군단",
    shareHint: "군단마다 맡을 사람을 고르세요. 시작한 뒤에도 바꿀 수 있습니다.",
    asks: (name: string, nation: string) => `${subject(name)} ${object(nation)} 함께 맡고 싶어 합니다`,
    /** The same, where there is no seat for them but that of `lost`, who is away. */
    asksForSeat: (name: string, nation: string, lost: string) => `${subject(name)} ${object(nation)} 함께 맡고 싶어 합니다. 받으면 자리를 비운 ${lost}의 자리에 앉습니다`,
    /** The title of the page, for who is in another tab. */
    asksTitle: (name: string) => `${subject(name)} 들어오기를 청합니다`,
    /** Somebody with the name of one who is away. `has`: something is left to them. */
    returns: (name: string, has: boolean) => `${name}의 이름으로 다시 들어오려는 사람이 있습니다. 받으면 ${name}의 자리에 앉${has ? "고, 맡았던 것을 그대로 가집니다" : "습니다"}`,
    giveBack: "받기",
    accept: "함께 맡기",
    refuse: "거절",
    /** `dealer`: who can give something, or "" if that is the player. */
    nothing: (dealer: string) => (dealer ? `맡은 군단이 없습니다. ${subject(dealer)} 군단 카드에서 넘겨줄 수 있습니다` : "맡은 군단이 없습니다. 군단 카드의 맡은 사람에서 나를 고르면 맡습니다"),
    idle: (names: string[]) => `${subject(names.join(", "))} 맡은 군단이 없습니다. 군단 카드의 맡은 사람에서 넘겨줄 수 있습니다`,
    away: (name: string) => `${subject(name)} 자리를 비웠습니다. 기다리거나 맡은 것을 이어받을 수 있습니다`,
    /** One of several was lost, and the match goes on. `what` they had. */
    stands: (name: string, what: string, silent: boolean) => `${name}의 ${silent ? "응답이 없습니다" : "연결이 끊겼습니다"}. 판은 계속 흐르고, 맡았던 ${topic(what)} 누가 이어받을 때까지 지휘 없이 남습니다`,
    takeOver: (name: string) => `${name}의 군단 이어받기`,
    /** What went from one to another: a corps by its name, or how many. */
    what: (corps: string[], divisions: number, works: boolean) =>
      [corps.length === 1 ? corps[0] : corps.length && `군단 ${corps.length}개`, divisions && `무소속 부대 ${divisions}개`, works && "생산과 보급"].filter(Boolean).join(", "),
    given: (by: string, what: string) => `${subject(by)} ${object(what)} 넘겼습니다`,
    /** By one who deals it out, from somebody else. */
    dealt: (by: string, from: string, what: string) => `${subject(by)} ${from}의 ${object(what)} 나에게 맡겼습니다`,
    taken: (by: string, to: string, what: string) => (to ? `${subject(by)} 내 ${object(what)} ${to}에게 맡겼습니다` : `${subject(by)} 내 ${object(what)} 이어받았습니다`),
    takenAway: (by: string, to: string, what: string) => (to ? `자리를 비운 동안 ${subject(by)} ${object(what)} ${to}에게 맡겼습니다` : `자리를 비운 동안 ${subject(by)} ${object(what)} 이어받았습니다`),
    others: (from: string, to: string, what: string) => `${from}의 ${subject(what)} ${to}에게 넘어갔습니다`,
    partedFleet: (ships: number) => `내 함대가 이미 아홉이라, 넘겨받은 군함 ${ships}척은 함대에 들지 않았습니다`,
    /** `waiting`: how many of them stand until they are ordered again. */
    partedEscort: (units: number, waiting: number) =>
      `호위하던 군함과 사단을 맡은 사람이 달라져, 부대 ${units}개의 함께 건너기를 그만두었습니다${waiting ? `. 아직 떠나지 않은 사단 ${waiting}개는 서서 명령을 기다립니다. 군함 없이 보내려면 그 사단이나 군단에 다시 명령하세요` : ""}`,
    /** Under the list of who leads it. */
    splitsEscort: (divisions: number) => `군함과 함께 건너려고 모이는 사단이 ${divisions}개 있습니다. 지금 넘기면 함께 건너지 않고 그 자리에 섭니다`,
    partedCorps: (name: string) => `${subject(name)} 야전군에서 빠져, 야전군의 작전을 멈췄습니다`,
  },
  staffDown: "작전 계산 없이 판만 보고 있습니다. 군단과 사단에 명령하려면 새로고침하세요.",
  staffInPage: "작전 계산이 화면과 따로 돌지 못해 화면이 자주 멎을 수 있습니다. 새로고침하면 대개 풀립니다.",
  staffDownOrder: "작전 계산이 멈춰 군단과 사단에 명령할 수 없습니다. 새로고침하면 다시 지휘합니다.",
  reload: "새로고침",
  lapsedDivisions: (n: number) => `다시 접속해서, 새 군단이 생기면 넣으려던 사단 ${n}개를 넣지 않았습니다. 필요하면 다시 넣으세요.`,
  strandedDivisions: (n: number) => `새 군단이 생기지 않았거나 다른 번호로 생겨, 거기에 넣으려던 사단 ${n}개를 넣지 않았습니다. 필요하면 다시 넣으세요.`,
  lapsedCorps: (n: number) => `다시 접속해서, 야전군이 생기면 넣으려던 군단 ${n}개를 넣지 않았습니다. 필요하면 다시 넣으세요.`,
  fellBehind: "화면이 판을 따라가지 못해 다시 접속했습니다. 작전은 그대로입니다.",
  planForgotten: "서버에 맡겨 둔 작전을 읽지 못해 빈 계획으로 시작합니다. 야전군의 묶음, 걸어 둔 작전, 새 사단 받기가 비워졌습니다. 자동 생산 목록은 차례와 목표가 처음으로 돌아가고, 맨 앞의 회복 두 줄과 직접 시킨 일 말고는 모두 꺼졌습니다. 작전을 다시 걸고, 경제 지도의 자동 생산 목록에서 쓰던 줄을 다시 켜세요.",
  planForgottenShort: '맡겨 둔 작전을 읽지 못해 비웠습니다 · 작전을 다시 걸고 자동 생산 목록을 다시 켜세요 · 비워진 것은 "지난 알림"에',
  planUndone: "마지막에 정한 것이 서버에 닿지 않아 되돌아갔습니다.",
  commandsUnheard: (n: number) => `연결이 끊겨, 마지막에 내린 명령 ${n}개가 적용되었는지 알 수 없습니다. 확인해 주세요.`,
  planShort: (n: number) => `직접 보낸 사단 ${n}개는 명령이 끊겨 보낸 곳까지 가지 않습니다. 확인하고 다시 보내세요.`,
  planOversized: "계획이 너무 커서 서버에 맡기지 못했습니다. 지금 접속이 끊기면 마지막으로 맡긴 계획으로 돌아갑니다.",
  fullWhilePaused: "멈춰 둔 동안 받을 수 있는 만큼을 다 받았습니다. 재개하면 다시 받습니다",
  commandRejected: (reason: string) => `명령 거부: ${reason}`,
  /** `ships`: how many of them are warships. */
  rejectedDivisions: (names: string[], ships: number, reason: string) => {
    if (names.length === 1) return `${names[0]} — ${reason}`;
    const divisions = names.length - ships;
    return `${[divisions && `사단 ${divisions}개`, ships && `군함 ${ships}척`].filter(Boolean).join(", ")} — ${reason}`;
  },
  reject: {
    [RejectReason.UNSPECIFIED]: "알 수 없는 이유",
    [RejectReason.MALFORMED]: "명령을 해석할 수 없습니다",
    [RejectReason.NOT_YOUR_DIVISION]: "내 사단이 아닙니다",
    [RejectReason.DIVISION_RETREATING]: "후퇴 중인 사단입니다",
    [RejectReason.UNKNOWN_PROVINCE]: "없는 칸입니다",
    [RejectReason.NO_PATH]: "그곳으로 가는 경로가 없습니다",
    [RejectReason.QUEUE_FULL]: "대기 중인 명령이 너무 많습니다",
    [RejectReason.MATCH_NOT_STARTED]: "판이 아직 시작되지 않았습니다",
    [RejectReason.NOT_YOUR_ARMY]: "내 군단이나 야전군이 아닙니다",
    [RejectReason.NOT_YOUR_CHARGE]: "같이 하는 사람이 맡은 부대입니다",
    [RejectReason.INVALID_LINE]: "거기에는 맡을 국경이나 해안이 없습니다. 해안을 지키려면 내 땅을 클릭하세요.",
    [RejectReason.UNKNOWN_COMMANDER]: "없는 군단장입니다",
    [RejectReason.INVALID_TARGET]: "통행 가능한 영토를 선택하세요.",
    [RejectReason.PLAN_FULL]: "예약 한도에 도달했습니다. 현재 명령이 끝나면 추가할 수 있습니다.",
    [RejectReason.NO_OBJECTIVE]: "실행하거나 수정할 명령이 없습니다.",
    [RejectReason.PERSISTENT]: "지속 임무 뒤에는 후속 명령을 예약할 수 없습니다.",
    [RejectReason.INVALID_FORMATION]: "조직의 소속이나 담당 구간을 확인하세요.",
    [RejectReason.STALE_ORDER]: "명령 목록이 바뀌었습니다. 목록을 확인하고 다시 선택하세요.",
    [RejectReason.CORPS_FULL]: "군단은 9개까지 둘 수 있습니다",
    [RejectReason.INVALID_SITE]: "아군이 통제하는 칸에만 지을 수 있습니다",
    [RejectReason.MAX_LEVEL]: "이미 그 레벨이거나 가장 높은 레벨입니다",
    [RejectReason.INVALID_ROUTE]: "철도는 이웃한 칸을 따라서만 놓을 수 있습니다",
    [RejectReason.NO_HUB]: "교전이 없는 아군 허브에서만 사단을 만들 수 있습니다",
    [RejectReason.NO_PORT]: "군함은 바다에 닿은 허브에서만 만들 수 있습니다",
    [RejectReason.UNKNOWN_WORK]: "그 일이나 부대가 이미 없습니다",
    [RejectReason.WORKS_FULL]: "벌여 둔 일이 너무 많습니다",
    [RejectReason.SENDS_FULL]: "걸어 둔 보내기가 너무 많습니다",
    [RejectReason.UNKNOWN_SEND]: "그 보내기가 이미 없습니다",
    [RejectReason.STALE]: "그사이 판이나 군단이 바뀌어 적용하지 않았습니다",
    [RejectReason.MATCH_OVER]: "판이 끝났거나 이미 졌습니다",
  } as Record<RejectReason, string>,
  error: {
    [ErrorCode.UNSPECIFIED]: "알 수 없는 오류",
    [ErrorCode.BAD_MESSAGE]: "서버가 메시지를 해석하지 못했습니다",
    [ErrorCode.UNSUPPORTED_VERSION]: "서버와 프로토콜 버전이 다릅니다. 페이지를 새로고침해 주세요.",
    [ErrorCode.UNKNOWN_MATCH]: "없는 방입니다",
    [ErrorCode.UNKNOWN_FACTION]: "지도가 바뀌어 그 나라가 없습니다. 나라를 다시 고르세요.",
    [ErrorCode.FACTION_TAKEN]: "이미 다른 사람이 잡은 나라입니다",
    [ErrorCode.NOT_JOINED]: "참가하지 않은 연결입니다",
    [ErrorCode.NOT_HOST]: "호스트만 할 수 있습니다",
    [ErrorCode.INVALID_SPEED]: "고를 수 없는 배속입니다",
    [ErrorCode.INVALID_TIME_LIMIT]: "고를 수 없는 제한 시간입니다",
    [ErrorCode.WRONG_SCENARIO]: "그 지도로 시작하지 못했습니다. 그사이 다른 지도로 판이 열렸습니다.",
    [ErrorCode.NO_VERSUS]: "그사이 다른 사람이 이 서버에서 판을 열었거나 상대를 찾고 있어 시작하지 못했습니다. 다시 고르세요.",
    [ErrorCode.TOO_MANY_PLAYERS]: "그 지도에는 나라가 모자랍니다. 대기실에서 사람이 앉은 나라가 더 많습니다.",
    [ErrorCode.SLOW_CONSUMER]: "연결이 느려 서버가 끊었습니다",
    [ErrorCode.SERVER_SHUTDOWN]: "서버가 종료되었습니다",
    [ErrorCode.JOIN_REFUSED]: "함께 맡기를 받아 주지 않았거나, 답할 사람이 나갔습니다. 시작한 판이면 30초 뒤에 다시 청할 수 있습니다",
    [ErrorCode.NOT_YOUR_CHARGE]: "맡지 않은 것은 넘길 수 없습니다",
  } as Record<ErrorCode, string>,
  /** The numbers of `?perf=1`: mean and worst of the last seconds, in ms. */
  perf: ({ gap, staff, tick, parts, draw, painting, perSecond, behind, undrawn, long, busy, heap, seconds }: PerfNumbers) => [
    `최근 ${seconds}초 · 평균 / 최장 (ms)`,
    `틱 간격     ${pair(gap)}`,
    `참모        ${pair(staff)}`,
    `화면, 틱마다 ${pair(tick)}`,
    ...parts.map(([part, ms]) => `  ${PERF_PARTS[part]} ${ms.toFixed(1)}`),
    `그리기      ${pair(draw)}  (칠하기 ${painting.toFixed(1)}) · 1초에 ${perSecond.toFixed(0)}번`,
    `밀림        ${pair(behind)} · 그리지 못한 틱 ${undrawn}`,
    `50ms 넘은 일 ${long}번 · 화면이 바쁜 몫 ${Math.round(busy * 100)}%${heap ? ` · 메모리 ${heap.toFixed(0)}MB` : ""}`,
  ].join("\n"),
};

interface MeanMost {
  mean: number;
  most: number;
}

export interface PerfNumbers {
  gap: MeanMost;
  staff: MeanMost;
  tick: MeanMost;
  parts: [Part, number][];
  draw: MeanMost;
  painting: number;
  perSecond: number;
  behind: MeanMost;
  undrawn: number;
  long: number;
  busy: number;
  heap: number;
  seconds: number;
}

const pair = ({ mean, most }: MeanMost) => `${mean.toFixed(1)} / ${most.toFixed(0)}`;

const PERF_PARTS: Record<Part, string> = {
  decode: "받아 풀기", store: "상태에 얹기", notices: "알림", panel: "패널", chrome: "위쪽 줄", armies: "군단", works: "생산 목록", draw: "그리기", paint: "칠하기",
};

/** What becomes of the operations of a corps that does not get to where it was sent. */
function waiting(more: boolean): string {
  return more ? " 하던 작전은 멈춰 있습니다. 작전 실행(V)을 누르면 돌아갑니다." : "";
}

function signed(n: number): string {
  return n < 0 ? String(n) : `+${n}`;
}

/** A mission's name after the nations it is about, as in "폴란드·발트 본토 섬멸". */
export function missionName({ kind, everyone, shore, borders, ports, coast }: Mission, nations: string[] | null): string {
  const guards = ports.length + coast.length > 0;
  if (shore || (everyone && guards && !borders.length)) return S.shoreFront;
  if (everyone) return guards ? S.homeFront : S.everyFront;
  if (!nations) return S.mission[kind];
  return (nations.length ? nations.join(", ") : S.unclaimed) + " " + S.mission[kind];
}

/** `resting` is how many divisions recover, if that is known. Without a `kind` it is about a direct movement. */
/** `cut`: how many more would rest, but are cut off from supply. */
export function waitLabel(wait: Wait, kind?: MissionKind, resting = 0, cut = 0, remedy = ""): string {
  const stuck = cut ? `사단 ${cut}개는 보급이 끊겨 회복하지 못함 · ${remedy}` : "";
  const both = (rest: string) => [resting && rest, stuck].filter(Boolean).join(" · ");
  if (wait === Wait.RECOVERING && (resting || cut)) return `대기 · ${both(`사단 ${resting}개 회복 중`)}`;
  if (wait === Wait.PARTIAL && kind === undefined) {
    return resting || cut ? `일부 이동 · ${both(`사단 ${resting}개 회복 중`)}` : "일부 이동 · 나머지는 회복 중이거나 경로 차단";
  }
  // A captured destroy target can still contain defenders who are retreating.
  if (wait === Wait.NO_TARGETS && (kind === MissionKind.MAINLAND || kind === MissionKind.POCKET)) {
    return "대기 · 대상지에서 적이 후퇴 중";
  }
  return S.wait[wait];
}
