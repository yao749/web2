#![forbid(unsafe_code)]
//! 第五章五子棋的领域模型：按账号配对、邀请、对局状态与胜负判定。
//!
//! 只表达业务规则与仓储端口，不依赖数据库 / HTTP：
//! - `PairState` 是持久化的配对文档（邀请、配对、棋局三张表），按账号各存一行、取并集；
//! - `invite / respond / play` 是纯状态迁移函数，供应用层编排；
//! - `GomokuRepository` 是持久化端口，由基础设施层实现事务与行锁。

use std::collections::BTreeMap;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};

use crate::error::{DomainError, DomainResult};

/// 棋盘 9×9 共 81 个交叉点，下标 = y * 9 + x。
pub const BOARD_SIZE: usize = 9;
pub const CELLS: usize = BOARD_SIZE * BOARD_SIZE;
/// 邀请有效期（秒）。
pub const INVITE_TTL_SECS: i64 = 45;
/// 超过该字符数的手机号等超长输入不视为合法账号。
const MAX_ACCOUNT_LEN: usize = 32;

/// 账号是否合法：字母数字、下划线、连字符，1~32 位。
pub fn valid_account(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= MAX_ACCOUNT_LEN
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// 与顺序无关的配对键，始终按字典序小|大。
pub fn pair_key(left: &str, right: &str) -> String {
    if left < right {
        format!("{left}|{right}")
    } else {
        format!("{right}|{left}")
    }
}

/// 落子后检查 `index` 处是否连成五子，返回赢家棋子（1 黑 / 2 白 / 0 未胜）。
pub fn winner(board: &[u8], index: usize) -> u8 {
    if index >= board.len() || board[index] == 0 {
        return 0;
    }
    let x = (index % BOARD_SIZE) as i32;
    let y = (index / BOARD_SIZE) as i32;
    let value = board[index];
    for (dx, dy) in [(1, 0), (0, 1), (1, 1), (1, -1)] {
        let mut count = 1;
        for sign in [-1, 1] {
            let mut nx = x + dx * sign;
            let mut ny = y + dy * sign;
            while (0..BOARD_SIZE as i32).contains(&nx) && (0..BOARD_SIZE as i32).contains(&ny) {
                let next = (ny * BOARD_SIZE as i32 + nx) as usize;
                if board[next] != value {
                    break;
                }
                count += 1;
                nx += dx * sign;
                ny += dy * sign;
            }
        }
        if count >= 5 {
            return value;
        }
    }
    0
}

/// 一条邀请：谁发给 `to`，什么时候发的（Unix 秒）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Invite {
    pub to: String,
    #[serde(default)]
    pub at: i64,
}

/// 一局棋：落子记录 `[x, y, 棋子]`、轮到谁、是否结束、赢家文本与修订号。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Game {
    #[serde(default)]
    pub moves: Vec<[usize; 3]>,
    #[serde(default)]
    pub turn: u8,
    #[serde(default)]
    pub over: bool,
    #[serde(default)]
    pub winner: String,
    #[serde(default)]
    pub rev: i64,
}

impl Game {
    fn fresh() -> Self {
        Self {
            moves: Vec::new(),
            turn: 1,
            over: false,
            winner: String::new(),
            rev: 1,
        }
    }
}

/// 配对文档：同一课件下一个账号行内的全量状态（邀请 / 配对 / 棋局）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PairState {
    pub invites: BTreeMap<String, Invite>,
    pub pairs: BTreeMap<String, String>,
    pub games: BTreeMap<String, Game>,
}

impl PairState {
    /// 合并另一份状态（同一对局里每个账号各持一份合并副本，取并集，后者覆盖同名键）。
    pub fn merge_from(&mut self, other: &PairState) {
        for (key, value) in &other.invites {
            self.invites.insert(key.clone(), value.clone());
        }
        for (key, value) in &other.pairs {
            self.pairs.insert(key.clone(), value.clone());
        }
        for (key, value) in &other.games {
            self.games.insert(key.clone(), value.clone());
        }
    }

    /// 账号当前的配对对象；未配对返回空串。
    pub fn partner_of(&self, account: &str) -> &str {
        self.pairs.get(account).map(String::as_str).unwrap_or("")
    }

    /// 账号是否已完成配对。
    pub fn is_paired(&self, account: &str) -> bool {
        !self.partner_of(account).is_empty()
    }

    /// 账号当前对局的键；未配对返回 None。
    pub fn game_key_for(&self, account: &str) -> Option<String> {
        let partner = self.partner_of(account);
        if partner.is_empty() {
            None
        } else {
            Some(pair_key(account, partner))
        }
    }

    /// 账号当前的对局；未配对或棋局尚未建立返回 None。
    pub fn game_of(&self, account: &str) -> Option<&Game> {
        self.game_key_for(account)
            .and_then(|key| self.games.get(&key))
    }

    /// 发给 `account` 的邀请来源列表（不含自己发给自己的），按字典序排序。
    pub fn incoming_invites(&self, account: &str) -> Vec<String> {
        let mut list: Vec<String> = self
            .invites
            .iter()
            .filter(|(from, invite)| from.as_str() != account && invite.to == account)
            .map(|(from, _)| from.clone())
            .collect();
        list.sort();
        list
    }
}

/// 发起邀请：`me` 邀请 `target`，同时撤掉别人发给我的旧邀请（等同放弃等待）。
pub fn invite(state: &mut PairState, me: &str, target: &str, now: i64) -> DomainResult<()> {
    if me == target {
        return Err(DomainError::invalid("不能邀请自己"));
    }
    if state.is_paired(me) || state.is_paired(target) {
        return Err(DomainError::invalid("其中一人已经完成配对"));
    }
    state.invites.insert(
        me.to_string(),
        Invite {
            to: target.to_string(),
            at: now,
        },
    );
    state
        .invites
        .retain(|from, invite| from == me || invite.to != me);
    Ok(())
}

/// 回应 `from` 发给 `me` 的邀请；`accept = true` 建立配对并开新局，拒绝只撤掉邀请。
pub fn respond(
    state: &mut PairState,
    me: &str,
    from: &str,
    accept: bool,
    now: i64,
) -> DomainResult<()> {
    let valid = state
        .invites
        .get(from)
        .is_some_and(|invite| invite.to == me && now - invite.at <= INVITE_TTL_SECS);
    if !valid {
        return Err(DomainError::invalid("邀请已失效，请让对方重新邀请"));
    }
    if state.is_paired(me) || state.is_paired(from) {
        return Err(DomainError::invalid("其中一人已经完成配对"));
    }
    state.invites.remove(from);
    if accept {
        let key = pair_key(me, from);
        state.pairs.insert(me.to_string(), from.to_string());
        state.pairs.insert(from.to_string(), me.to_string());
        state.games.insert(key, Game::fresh());
    }
    Ok(())
}

/// 落子：按已有记录重放棋盘，校验配对、轮次与空位后写入，并判定胜负。
pub fn play(state: &mut PairState, me: &str, index: usize) -> DomainResult<()> {
    if index >= CELLS {
        return Err(DomainError::invalid("落子位置无效"));
    }
    let partner = state.partner_of(me).to_string();
    if partner.is_empty() {
        return Err(DomainError::invalid("请先完成配对"));
    }
    if state.pairs.get(me).map(String::as_str) != Some(partner.as_str())
        || state.pairs.get(&partner).map(String::as_str) != Some(me)
    {
        return Err(DomainError::invalid("配对已失效"));
    }
    let key = pair_key(me, &partner);
    let mut game = state.games.get(&key).cloned().unwrap_or_else(Game::fresh);
    if game.over {
        return Err(DomainError::invalid("本局已经结束"));
    }
    let mut board = [0u8; CELLS];
    for (turn, m) in game.moves.iter().enumerate() {
        if m[0] >= CELLS || m[1] >= CELLS {
            return Err(DomainError::internal("棋局数据损坏"));
        }
        board[m[1]] = if turn.is_multiple_of(2) { 1 } else { 2 };
    }
    if board[index] != 0 {
        return Err(DomainError::invalid("这个位置已有棋子"));
    }
    // 先手固定为账号字典序更小的一方，双方看到的回合归属一致。
    let first = if me < partner.as_str() {
        me.to_string()
    } else {
        partner.clone()
    };
    let second = if first == me {
        partner.clone()
    } else {
        me.to_string()
    };
    let my_turn = if game.moves.len().is_multiple_of(2) {
        first.as_str()
    } else {
        second.as_str()
    };
    if my_turn != me {
        return Err(DomainError::invalid("还没轮到你落子"));
    }
    let value: u8 = if game.moves.len().is_multiple_of(2) {
        1
    } else {
        2
    };
    board[index] = value;
    game.moves.push([index, index, value as usize]);
    let won = winner(&board, index);
    game.turn = if won == 0 { 3 - value } else { value };
    game.over = won != 0;
    game.winner = match won {
        1 => "黑".to_string(),
        2 => "白".to_string(),
        _ => String::new(),
    };
    game.rev += 1;
    state.games.insert(key, game);
    Ok(())
}

/// 名册中的一位学生账号。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RosterEntry {
    pub account: String,
    pub name: String,
}

/// `state` 查询返回给前端的快照。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GomokuSnapshot {
    pub account: String,
    pub name: String,
    pub roster: Vec<RosterEntry>,
    pub partner: String,
    pub invites: Vec<String>,
    pub game: Option<Game>,
}

/// 五子棋配对状态仓储端口（按课件 + 账号行存储，事务与行锁由基础设施实现）。
#[async_trait]
pub trait GomokuRepository: Send + Sync {
    /// 课程在册学生账号 -> 姓名。
    async fn roster_names(&self, course_id: &str) -> DomainResult<Vec<RosterEntry>>;
    /// 账号是否为本课程在册学生。
    async fn is_roster_member(&self, course_id: &str, account_id: &str) -> DomainResult<bool>;
    /// 读取账号自己的那一行配对状态；无记录或内容损坏时返回默认空状态。
    async fn read_state(
        &self,
        course_id: &str,
        material_id: &str,
        account_id: &str,
    ) -> DomainResult<PairState>;
    /// 开事务：按账号字典序建行并加行锁 → 合并涉及账号的状态 → 执行 `mutate` → 写回所有账号行 → 提交。
    /// `mutate` 返回错误时事务回滚，不写入。
    async fn mutate_state(
        &self,
        course_id: &str,
        material_id: &str,
        accounts: &[String],
        mutate: &(dyn for<'s> Fn(&'s mut PairState) -> DomainResult<()> + Send + Sync),
    ) -> DomainResult<PairState>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pair_key_is_order_independent() {
        assert_eq!(
            pair_key("20260101", "20260102"),
            pair_key("20260102", "20260101")
        );
        assert_eq!(pair_key("20260101", "20260102"), "20260101|20260102");
    }

    #[test]
    fn valid_account_accepts_roster_ids_and_rejects_bad_input() {
        assert!(valid_account("20260101"));
        assert!(valid_account("stu-a_1"));
        assert!(!valid_account(""));
        assert!(!valid_account("a b"));
        assert!(!valid_account(&"x".repeat(33)));
    }

    #[test]
    fn detects_five_in_all_directions() {
        for (dx, dy) in [(1, 0), (0, 1), (1, 1), (1, -1)] {
            let mut board = [0u8; 81];
            let x = 4i32;
            let y = 4i32;
            for step in -2..=2 {
                board[((y + dy * step) * 9 + x + dx * step) as usize] = 1;
            }
            assert_eq!(winner(&board, (y * 9 + x) as usize), 1);
        }
    }

    #[test]
    fn rejects_four_and_mixed_stones() {
        let mut board = [0u8; 81];
        for x in 3..7 {
            board[7 * 9 + x] = 1;
        }
        assert_eq!(winner(&board, 7 * 9 + 5), 0);
        board[7 * 9 + 7] = 2;
        board[7 * 9 + 8] = 1;
        assert_eq!(winner(&board, 7 * 9 + 5), 0);
    }

    #[test]
    fn invite_respond_and_merge_round_trip() {
        let mut a = PairState::default();
        invite(&mut a, "20260102", "20260101", 100).unwrap();
        assert_eq!(a.incoming_invites("20260101"), vec!["20260102".to_string()]);
        assert_eq!(a.incoming_invites("20260102"), Vec::<String>::new());

        let mut b = PairState::default();
        b.merge_from(&a);
        respond(&mut b, "20260101", "20260102", true, 120).unwrap();
        assert_eq!(b.partner_of("20260101"), "20260102");
        assert_eq!(b.partner_of("20260102"), "20260101");
        assert!(b.invites.is_empty());
        assert_eq!(b.game_of("20260101").unwrap().rev, 1);

        // 超过 45 秒的邀请失效
        let mut stale = PairState::default();
        invite(&mut stale, "20260102", "20260101", 100).unwrap();
        assert!(respond(&mut stale, "20260101", "20260102", true, 200).is_err());
    }

    #[test]
    fn play_enforces_turn_and_detects_winner() {
        let mut state = PairState::default();
        invite(&mut state, "20260101", "20260102", 1).unwrap();
        respond(&mut state, "20260102", "20260101", true, 2).unwrap();
        // 字典序小的 20260101 执黑先手
        assert!(play(&mut state, "20260102", 0).is_err());
        for step in 0..4 {
            play(&mut state, "20260101", 40 + step).unwrap();
            play(&mut state, "20260102", step).unwrap();
        }
        play(&mut state, "20260101", 44).unwrap();
        let game = state.game_of("20260101").unwrap();
        assert!(game.over);
        assert_eq!(game.winner, "黑");
        assert_eq!(game.turn, 1);
        assert!(play(&mut state, "20260102", 50).is_err());
    }
}
