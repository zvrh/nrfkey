//! Exchange length-prefixed CTAP messages with the independent host verifier.
use opensk::ctap::{Channel, CtapState};
use opensk::env::test::TestEnv;
use std::io::{self, Read, Write};

fn main() -> io::Result<()> {
    let mut env = TestEnv::default();
    let mut state = CtapState::new(&mut env);
    let mut input = io::stdin().lock();
    let mut output = io::stdout().lock();
    let mut size = [0; 2];
    while input.read_exact(&mut size).is_ok() {
        let mut request = vec![0; u16::from_be_bytes(size) as usize];
        input.read_exact(&mut request)?;
        let reply = state.process_command(&mut env, &request, Channel::MainHid([1; 4]));
        output.write_all(&u16::try_from(reply.len()).unwrap().to_be_bytes())?;
        output.write_all(&reply)?;
        output.flush()?;
    }
    Ok(())
}
