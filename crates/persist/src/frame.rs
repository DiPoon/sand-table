//! 레코드 하나를 감싸는 틀: `[길이 u32][본문][CRC32C u32]`(persistence.md §3).
//!
//! 길이와 체크섬이 있어서, 읽는 쪽은 쓰다 만 레코드나 망가진 레코드를 알아본다.

/// 틀 하나의 본문이 가질 수 있는 가장 큰 길이. 망가진 길이 칸이 큰 값을 적어도 그만큼
/// 읽으려 들지 않는다.
pub(crate) const MAX_PAYLOAD: usize = 64 << 20;

/// `payload`를 틀에 넣어 `out` 끝에 붙인다.
pub(crate) fn append(out: &mut Vec<u8>, payload: &[u8]) {
    let len = u32::try_from(payload.len()).expect("본문은 4GiB보다 작다");
    out.extend_from_slice(&len.to_le_bytes());
    out.extend_from_slice(payload);
    out.extend_from_slice(&crc32c::crc32c(payload).to_le_bytes());
}

/// `bytes`의 맨 앞에서 틀 하나를 읽어 (본문, 나머지)를 돌려준다.
///
/// 온전한 틀이 없으면(길이가 모자라거나, 길이 칸이 터무니없거나, 체크섬이 틀리면)
/// `None`이다. 로그의 끝이 잘렸거나 망가졌다는 뜻이다.
pub(crate) fn split(bytes: &[u8]) -> Option<(&[u8], &[u8])> {
    let (len, rest) = bytes.split_first_chunk::<4>()?;
    let len = usize::try_from(u32::from_le_bytes(*len)).ok()?;
    if len > MAX_PAYLOAD || rest.len() < len + 4 {
        return None;
    }
    let (payload, rest) = rest.split_at(len);
    let (checksum, rest) = rest.split_first_chunk::<4>()?;
    if u32::from_le_bytes(*checksum) != crc32c::crc32c(payload) {
        return None;
    }
    Some((payload, rest))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_frame_reads_back_and_damage_is_noticed() {
        let mut bytes = Vec::new();
        append(&mut bytes, b"hello");
        bytes.push(7);
        assert_eq!(split(&bytes), Some((&b"hello"[..], &[7u8][..])));

        // 앞의 4바이트(길이)를 뺀 어디를 고쳐도 체크섬이 알아본다.
        for at in 4..bytes.len() - 1 {
            let mut bad = bytes.clone();
            bad[at] ^= 1;
            assert_eq!(split(&bad), None, "byte {at}");
        }
        assert_eq!(split(&bytes[..bytes.len() - 2]), None);
    }
}
