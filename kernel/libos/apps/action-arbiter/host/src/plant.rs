// SPDX-License-Identifier: MPL-2.0

//! Line protocol to the optional, local MuJoCo plant.

use std::{
    env,
    io::{self, BufRead, BufReader, Write},
    process::{Child, ChildStdin, ChildStdout, Command, Stdio},
};

/// A lossless join key for host events and physical steps, independent of position.
pub(super) struct ActionId(pub(super) aster_action_arbiter::Command);

impl std::fmt::Display for ActionId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let c = self.0;
        write!(
            f,
            "{}:{}:{}:{}:{}:{}",
            c.authority().epoch,
            c.authority().policy_session,
            c.observation_tick(),
            c.sequence(),
            c.index(),
            c.tick()
        )
    }
}

pub(super) struct Plant {
    child: Child,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
    reply: String,
}

impl Plant {
    pub(super) fn from_env() -> io::Result<Option<Self>> {
        let Some(script) = env::var_os("ASTER_ARBITER_MUJOCO") else {
            return Ok(None);
        };
        let python = env::var_os("ASTER_ARBITER_PYTHON").unwrap_or_else(|| "python3".into());
        let seed = env::var_os("ASTER_ARBITER_SEED").unwrap_or_else(|| "0".into());
        let trace = env::var_os("ASTER_ARBITER_PHYSICS_LOG").ok_or_else(|| {
            io::Error::other("set ASTER_ARBITER_PHYSICS_LOG for the MuJoCo plant")
        })?;
        let mut child = Command::new(python)
            .arg("-u")
            .arg(script)
            .arg("--seed")
            .arg(seed)
            .arg("--trace")
            .arg(trace)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()?;
        let input = child.stdin.take().expect("piped plant stdin");
        let output = BufReader::new(child.stdout.take().expect("piped plant stdout"));
        let mut plant = Self {
            child,
            input,
            output,
            reply: String::new(),
        };
        plant.expect("READY")?;
        Ok(Some(plant))
    }

    pub(super) fn step(
        &mut self,
        tick: u64,
        backup: bool,
        action: Option<aster_action_arbiter::Command>,
    ) -> io::Result<()> {
        match action {
            Some(command) => writeln!(
                self.input,
                "{tick} apply {} {}",
                command.position_mm(),
                ActionId(command)
            )?,
            None if backup => writeln!(self.input, "{tick} backup")?,
            None => writeln!(self.input, "{tick} hold")?,
        }
        if let Some(command) = action {
            self.expect(&format!("OK {}", ActionId(command)))
        } else {
            self.expect("OK")
        }
    }

    pub(super) fn disturb(&mut self) -> io::Result<()> {
        writeln!(self.input, "disturb")?;
        self.expect("OK")
    }

    fn expect(&mut self, expected: &str) -> io::Result<()> {
        self.reply.clear();
        self.output.read_line(&mut self.reply)?;
        if self.reply.trim_end() != expected {
            return Err(io::Error::other(format!(
                "expected plant reply {expected}, got {:?}",
                self.reply
            )));
        }
        Ok(())
    }
}

impl Drop for Plant {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
