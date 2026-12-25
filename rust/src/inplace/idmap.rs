//! From an id to its slot, in about 5 bytes a row: open addressing over slot numbers alone (the id is read from the slot), in shards that
//! grow one by one, so that the map is never held twice.

const SHARDS: usize = 256;
const NONE: u32 = u32::MAX;

pub(crate) struct IdMap {
    shards: Vec<Shard>,
}

#[derive(Default, Clone)]
struct Shard {
    slots: Vec<u32>,
    held: usize,
}

fn hash(id: i64) -> u64 {
    let x = (id as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    (x ^ (x >> 32)).wrapping_mul(0xD6E8_FEB8_6659_FD93)
}

impl Shard {
    fn home(&self, h: u64) -> usize {
        (((h & 0xffff_ffff) * self.slots.len() as u64) >> 32) as usize
    }

    fn next(&self, i: usize) -> usize {
        if i + 1 == self.slots.len() { 0 } else { i + 1 }
    }

    /// the place of `id`, or the empty place where it goes
    fn find(&self, id: i64, h: u64, id_of: &impl Fn(u32) -> i64) -> usize {
        let mut i = self.home(h);
        while self.slots[i] != NONE && id_of(self.slots[i]) != id {
            i = self.next(i);
        }
        i
    }

    fn grow(&mut self, id_of: &impl Fn(u32) -> i64) {
        let n = (self.slots.len() + self.slots.len() / 4).max(8);
        let old = std::mem::replace(&mut self.slots, vec![NONE; n]);
        for s in old.into_iter().filter(|&s| s != NONE) {
            let id = id_of(s);
            let at = self.find(id, hash(id), id_of);
            self.slots[at] = s;
        }
    }
}

impl IdMap {
    pub(crate) fn new() -> IdMap {
        IdMap {
            shards: vec![Shard::default(); SHARDS],
        }
    }

    fn shard(h: u64) -> usize {
        (h >> 56) as usize % SHARDS
    }

    pub(crate) fn get(&self, id: i64, id_of: impl Fn(u32) -> i64) -> Option<u32> {
        let h = hash(id);
        let s = &self.shards[Self::shard(h)];
        if s.held == 0 {
            return None;
        }
        Some(s.slots[s.find(id, h, &id_of)]).filter(|&x| x != NONE)
    }

    /// `id` is not in the map
    pub(crate) fn insert(&mut self, id: i64, slot: u32, id_of: impl Fn(u32) -> i64) {
        let h = hash(id);
        let s = &mut self.shards[Self::shard(h)];
        if (s.held + 1) * 5 > s.slots.len() * 4 {
            s.grow(&id_of);
        }
        let at = s.find(id, h, &id_of);
        s.slots[at] = slot;
        s.held += 1;
    }

    pub(crate) fn remove(&mut self, id: i64, id_of: impl Fn(u32) -> i64) -> Option<u32> {
        let h = hash(id);
        let s = &mut self.shards[Self::shard(h)];
        if s.held == 0 {
            return None;
        }
        let mut hole = s.find(id, h, &id_of);
        let slot = s.slots[hole];
        if slot == NONE {
            return None;
        }
        // the places behind it move up while that brings them nearer to their home, so that no mark is left behind
        let mut i = hole;
        loop {
            i = s.next(i);
            let x = s.slots[i];
            if x == NONE {
                break;
            }
            let home = s.home(hash(id_of(x)));
            let stays = if hole <= i {
                hole < home && home <= i
            } else {
                hole < home || home <= i
            };
            if !stays {
                s.slots[hole] = x;
                hole = i;
            }
        }
        s.slots[hole] = NONE;
        s.held -= 1;
        Some(slot)
    }

    pub(crate) fn len(&self) -> usize {
        self.shards.iter().map(|s| s.held).sum()
    }

    pub(crate) fn bytes(&self) -> usize {
        self.shards.iter().map(|s| s.slots.capacity() * 4).sum()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_answers_as_a_hash_map_does() {
        let mut ids: Vec<i64> = Vec::new();
        let mut want = std::collections::HashMap::new();
        let mut map = IdMap::new();
        let mut x = 1u64;
        for _ in 0..if cfg!(miri) { 500 } else { 60_000 } {
            x = x.wrapping_mul(6364136223846793005).wrapping_add(1);
            let id = (x >> 40) as i64 % if cfg!(miri) { 40 } else { 5000 } - 20;
            if x >> 33 & 1 == 0 {
                want.entry(id).or_insert_with(|| {
                    ids.push(id);
                    let slot = ids.len() as u32 - 1;
                    map.insert(id, slot, |s| ids[s as usize]);
                    slot
                });
            } else {
                assert_eq!(map.remove(id, |s| ids[s as usize]), want.remove(&id));
            }
            assert_eq!(map.get(id, |s| ids[s as usize]), want.get(&id).copied());
        }
        assert_eq!(map.len(), want.len());
        for (&id, &slot) in &want {
            assert_eq!(map.get(id, |s| ids[s as usize]), Some(slot));
        }
    }
}
