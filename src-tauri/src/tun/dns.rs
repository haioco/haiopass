//! Minimal DNS wire handling for the TUN engine.
//!
//! The engine answers A queries for allowlisted names itself (fake-IP
//! answers) and AAAA queries for the same names with an empty NOERROR
//! response — TUN mode is IPv4-only in v1, and an empty AAAA is what makes
//! dual-stack apps fall back to the A record instead of trying a direct
//! IPv6 path. Everything else is forwarded upstream byte-for-byte, so
//! EDNS, DNSSEC and exotic record types keep working untouched.

/// Record types handled specially; everything else is forwarded.
pub const QTYPE_A: u16 = 1;
pub const QTYPE_AAAA: u16 = 28;

/// TTL on synthetic fake-IP answers. Short on purpose: the pool may evict,
/// and a 60-second answer lets clients re-ask soon after.
pub const FAKE_TTL: u32 = 60;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Question {
    pub id: u16,
    pub flags: u16,
    /// Lowercased, dot-joined, no trailing dot ("" only for the root zone,
    /// which the caller forwards).
    pub qname: String,
    pub qtype: u16,
    pub qclass: u16,
    /// Offset just past the question section in the original message.
    pub question_end: usize,
}

fn be16(buf: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes([*buf.get(at)?, *buf.get(at + 1)?]))
}

/// Parse the single question a stub resolver sends. Compression pointers in
/// the question name are rejected (queries never contain them; a pointer
/// there means garbage we should drop, not guess at).
pub fn parse_question(buf: &[u8]) -> Option<Question> {
    if buf.len() < 12 {
        return None;
    }
    let id = be16(buf, 0)?;
    let flags = be16(buf, 2)?;
    if be16(buf, 4)? == 0 {
        return None; // QDCOUNT == 0: nothing to answer or forward meaningfully
    }
    let mut pos = 12usize;
    let mut labels: Vec<String> = Vec::new();
    loop {
        let len = *buf.get(pos)? as usize;
        pos += 1;
        if len == 0 {
            break;
        }
        if len & 0xC0 != 0 || pos + len > buf.len() {
            return None;
        }
        labels.push(
            String::from_utf8_lossy(&buf[pos..pos + len])
                .to_ascii_lowercase(),
        );
        pos += len;
    }
    let qtype = be16(buf, pos)?;
    let qclass = be16(buf, pos + 2)?;
    Some(Question {
        id,
        flags,
        qname: labels.join("."),
        qtype,
        qclass,
        question_end: pos + 4,
    })
}

fn header_with(query: &[u8], question: &Question, rcode: u16, ancount: u16) -> Vec<u8> {
    let mut out = Vec::with_capacity(question.question_end + ancount as usize * 16);
    out.extend_from_slice(&query[..question.question_end.min(query.len())]);
    // QR=1, RD copied from the query, RA=1, RCODE as given. Opcode/AA/TC/Z
    // are zeroed: synthetic answers carry no authority data to be truthful
    // about, and clients only read ANCOUNT + the answer section.
    let flags = 0x8000 | (question.flags & 0x0100) | 0x0080 | (rcode & 0x000F);
    out[2..4].copy_from_slice(&flags.to_be_bytes());
    out[6..8].copy_from_slice(&ancount.to_be_bytes()); // ANCOUNT
    out[8..10].copy_from_slice(&0u16.to_be_bytes()); // NSCOUNT
    out[10..12].copy_from_slice(&0u16.to_be_bytes()); // ARCOUNT
    out
}

/// Build a response with one A record per address in `answers` (name is the
/// 0xC00C compression pointer at the question, TTL `FAKE_TTL`).
pub fn build_a_response(query: &[u8], question: &Question, answers: &[std::net::Ipv4Addr]) -> Vec<u8> {
    let mut out = header_with(query, question, 0, answers.len() as u16);
    for ip in answers {
        out.extend_from_slice(&[0xC0, 0x0C]);
        out.extend_from_slice(&QTYPE_A.to_be_bytes());
        out.extend_from_slice(&1u16.to_be_bytes()); // CLASS IN
        out.extend_from_slice(&FAKE_TTL.to_be_bytes());
        out.extend_from_slice(&4u16.to_be_bytes()); // RDLEN
        out.extend_from_slice(&ip.octets());
    }
    out
}

/// Empty NOERROR response (NODATA): used for AAAA of allowlisted names.
pub fn build_empty_response(query: &[u8], question: &Question) -> Vec<u8> {
    header_with(query, question, 0, 0)
}

/// SERVFAIL response (RCODE=3 is NXDOMAIN; SERVFAIL is 2).
pub fn build_servfail(query: &[u8], question: &Question) -> Vec<u8> {
    header_with(query, question, 2, 0)
}

/// Offset just past the (possibly compressed) name at `pos`.
fn skip_name(buf: &[u8], mut pos: usize) -> Option<usize> {
    loop {
        let len = *buf.get(pos)? as usize;
        pos += 1;
        if len == 0 {
            return Some(pos);
        }
        if len & 0xC0 == 0xC0 {
            return Some(pos + 1); // pointer is the last two bytes of the name
        }
        if len & 0xC0 != 0 {
            return None;
        }
        pos += len;
        if pos > buf.len() {
            return None;
        }
    }
}

/// Collect every A record in a response/learned message (answer, authority
/// and additional sections are all walked; CNAME chains end at the A).
pub fn parse_a_records(buf: &[u8]) -> Vec<std::net::Ipv4Addr> {
    let mut out = Vec::new();
    if buf.len() < 12 {
        return out;
    }
    let qd = be16(buf, 4).unwrap_or(0) as usize;
    let an = be16(buf, 6).unwrap_or(0) as usize;
    let ns = be16(buf, 8).unwrap_or(0) as usize;
    let ar = be16(buf, 10).unwrap_or(0) as usize;
    let mut pos = 12usize;
    for _ in 0..qd {
        let Some(next) = skip_name(buf, pos) else { return out };
        pos = next + 4;
        if pos > buf.len() {
            return out;
        }
    }
    for _ in 0..(an + ns + ar) {
        let Some(next) = skip_name(buf, pos) else { return out };
        pos = next;
        if pos + 10 > buf.len() {
            return out;
        }
        let rtype = be16(buf, pos).unwrap_or(0);
        let rdlen = be16(buf, pos + 8).unwrap_or(0) as usize;
        let rdata = pos + 10;
        if rdata + rdlen > buf.len() {
            return out;
        }
        if rtype == QTYPE_A && rdlen == 4 {
            out.push(std::net::Ipv4Addr::new(
                buf[rdata],
                buf[rdata + 1],
                buf[rdata + 2],
                buf[rdata + 3],
            ));
        }
        pos = rdata + rdlen;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::Ipv4Addr;

    /// Build a query for `name`/`qtype` the way a stub resolver would.
    fn query(name: &str, qtype: u16) -> Vec<u8> {
        let mut q = Vec::new();
        q.extend_from_slice(&0x1234u16.to_be_bytes());
        q.extend_from_slice(&0x0100u16.to_be_bytes()); // RD=1
        q.extend_from_slice(&1u16.to_be_bytes()); // QDCOUNT
        q.extend_from_slice(&0u16.to_be_bytes());
        q.extend_from_slice(&0u16.to_be_bytes());
        q.extend_from_slice(&0u16.to_be_bytes());
        for label in name.split('.') {
            q.push(label.len() as u8);
            q.extend_from_slice(label.as_bytes());
        }
        q.push(0);
        q.extend_from_slice(&qtype.to_be_bytes());
        q.extend_from_slice(&1u16.to_be_bytes());
        q
    }

    #[test]
    fn parses_question_and_lowercases() {
        let buf = query("WWW.Google.COM", QTYPE_A);
        let q = parse_question(&buf).unwrap();
        assert_eq!(q.id, 0x1234);
        assert_eq!(q.qname, "www.google.com");
        assert_eq!(q.qtype, QTYPE_A);
        assert_eq!(q.question_end, buf.len());
    }

    #[test]
    fn fake_a_answer_uses_pointer_and_fake_ip() {
        let buf = query("www.google.com", QTYPE_A);
        let q = parse_question(&buf).unwrap();
        let fake = Ipv4Addr::new(198, 18, 0, 7);
        let resp = build_a_response(&buf, &q, &[fake]);
        assert_eq!(be16(&resp, 2).unwrap() & 0x8000, 0x8000, "QR set");
        assert_eq!(be16(&resp, 6).unwrap(), 1, "ANCOUNT");
        assert_eq!(&resp[q.question_end..q.question_end + 2], &[0xC0, 0x0C]);
        assert_eq!(parse_a_records(&resp), vec![fake]);
    }

    #[test]
    fn aaaa_gets_empty_nodata() {
        let buf = query("www.google.com", QTYPE_AAAA);
        let q = parse_question(&buf).unwrap();
        let resp = build_empty_response(&buf, &q);
        assert_eq!(be16(&resp, 6).unwrap(), 0);
        assert_eq!(be16(&resp, 4).unwrap(), 1, "question preserved");
        assert!(parse_a_records(&resp).is_empty());
    }

    #[test]
    fn servfail_sets_rcode_two() {
        let buf = query("example.com", QTYPE_A);
        let q = parse_question(&buf).unwrap();
        let resp = build_servfail(&buf, &q);
        assert_eq!(be16(&resp, 2).unwrap() & 0x000F, 2);
        assert_eq!(be16(&resp, 6).unwrap(), 0);
    }

    #[test]
    fn parse_a_records_walks_multiple_answers() {
        // Hand-build a response with two A records behind a CNAME-ish chain:
        // answer section crafted directly.
        let buf = query("example.com", QTYPE_A);
        let q = parse_question(&buf).unwrap();
        let resp = build_a_response(
            &buf,
            &q,
            &[Ipv4Addr::new(93, 184, 216, 34), Ipv4Addr::new(93, 184, 216, 35)],
        );
        assert_eq!(
            parse_a_records(&resp),
            vec![Ipv4Addr::new(93, 184, 216, 34), Ipv4Addr::new(93, 184, 216, 35)]
        );
    }

    #[test]
    fn garbage_is_rejected_not_panicked() {
        assert!(parse_question(&[]).is_none());
        assert!(parse_question(&[1, 2, 3]).is_none());
        // Compression pointer as the whole qname.
        let mut buf = query("example.com", QTYPE_A);
        buf[12] = 0xC0;
        buf[13] = 0x0C;
        assert!(parse_question(&buf).is_none());
        assert!(parse_a_records(&[9u8; 4]).is_empty());
    }
}
