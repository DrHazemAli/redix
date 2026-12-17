use rr_resp::parse_buffer;

#[test]
fn parses_fragmented_and_pipelined_commands() {
    let first = b"*2\r\n$3\r\nGET\r\n$3\r\nfoo\r\n";
    let second = b"*1\r\n$4\r\nPING\r\n";
    let mut buffer = Vec::new();
    assert!(parse_buffer(&buffer, 0).unwrap().is_none());
    for chunk in first.chunks(5) {
        buffer.extend_from_slice(chunk);
        if buffer.len() < first.len() {
            assert!(parse_buffer(&buffer, 0).unwrap().is_none());
        }
    }
    let (args, cursor) = parse_buffer(&buffer, 0).unwrap().unwrap();
    assert_eq!(args, vec![b"GET".to_vec(), b"foo".to_vec()]);
    assert_eq!(cursor, first.len());
    buffer.extend_from_slice(second);
    let (args, cursor2) = parse_buffer(&buffer, cursor).unwrap().unwrap();
    assert_eq!(args, vec![b"PING".to_vec()]);
    assert_eq!(cursor2, buffer.len());
}

#[test]
fn parses_inline_and_rejects_bad_frames() {
    let mut buffer = b"PING hello\r\n".to_vec();
    let (args, cursor) = parse_buffer(&buffer, 0).unwrap().unwrap();
    assert_eq!(args, vec![b"PING".to_vec(), b"hello".to_vec()]);
    assert_eq!(cursor, buffer.len());
    buffer.clear();
    buffer.extend_from_slice(b"*1\r\n:5\r\n");
    assert!(parse_buffer(&buffer, 0).is_err());
    buffer.clear();
    buffer.extend_from_slice(b"*2\r\n$3\r\nGET\r\n$3\r\nfooXX");
    assert!(parse_buffer(&buffer, 0).is_err());
}
