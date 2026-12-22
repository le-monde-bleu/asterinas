// SPDX-License-Identifier: MPL-2.0
/// Recursive, typed service composition. State belongs to each stage.
#[derive(Default)]
pub struct Then<L, R>(pub L, pub R);
impl<I, L: Stage<I>, R: Stage<L::Output>> Stage<I> for Then<L, R> {
    type Output = R::Output;
    fn apply(&mut self, input: I) -> Self::Output {
        self.1.apply(self.0.apply(input))
    }
}

#[derive(Default)]
pub struct Decode<const MAGIC: u16>;
impl<const MAGIC: u16> Stage<[u8; 8]> for Decode<MAGIC> {
    type Output = Message;
    fn apply(&mut self, [a, b, c, d, e, f, g, h]: [u8; 8]) -> Message {
        let kind = if u16::from_le_bytes([a, b]) == MAGIC {
            u16::from_le_bytes([c, d])
        } else {
            0
        };
        Message {
            kind,
            value: u32::from_le_bytes([e, f, g, h]),
        }
    }
}

/// Route only the service identifiers admitted by this image.
#[derive(Default)]
pub struct Route<const MASK: u64>;
impl<const MASK: u64> Stage<Message> for Route<MASK> {
    type Output = Message;
    fn apply(&mut self, mut message: Message) -> Message {
        if message.kind >= 64 || MASK & (1u64 << message.kind) == 0 {
            message.kind = 0;
        }
        message
    }
}

#[derive(Default)]
pub struct Handler<D>(pub D);
impl<D: Device> Stage<Message> for Handler<D> {
    type Output = u16;
    fn apply(&mut self, m: Message) -> u16 {
        self.0.handle(m)
    }
}
