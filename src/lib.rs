use std::{
    array::from_fn,
    mem::MaybeUninit,
    ops::{Deref, DerefMut},
};

#[derive(Debug)]
pub struct RingTable<T, const N: usize> {
    end: usize,
    entries: [MaybeUninit<T>; N],
}

impl<T, const N: usize> Default for RingTable<T, N> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T: Clone, const N: usize> Clone for RingTable<T, N> {
    fn clone(&self) -> Self {
        let mut entries = from_fn(|_| MaybeUninit::uninit());
        unsafe {
            for i in 0..self.end.min(N) {
                entries[i].write(self.entries[i].assume_init_ref().clone());
            }
        }
        Self {
            end: self.end,
            entries,
        }
    }
}

pub struct RingTableIter<'a, T, const N: usize> {
    ring_table: &'a RingTable<T, N>,
    index: usize,
}

impl<'a, T, const N: usize> Iterator for RingTableIter<'a, T, N> {
    type Item = (usize, &'a T);

    fn next(&mut self) -> Option<Self::Item> {
        if self.index < self.ring_table.end {
            let key = self.index;
            self.index += 1;
            let value = unsafe { self.ring_table.get_unchecked(key) };
            Some((key, value))
        } else {
            None
        }
    }
}

pub struct RingTableMapChunksIter<'a, T, const N: usize, F, U>
where
    F: FnMut(&T) -> Option<U>,
{
    ring_table: &'a RingTable<T, N>,
    index: usize,
    chunk_size: usize,
    mapper: F,
}

impl<'a, T, const N: usize, F, U> Iterator for RingTableMapChunksIter<'a, T, N, F, U>
where
    F: FnMut(&T) -> Option<U>,
{
    type Item = (usize, Vec<U>);

    fn next(&mut self) -> Option<Self::Item> {
        let mut chunk = Vec::new();
        let mut first_key = self.index;
        while self.index < self.ring_table.end && chunk.len() < self.chunk_size {
            let key = self.index;
            self.index += 1;
            let entry = unsafe { self.ring_table.get_unchecked(key) };
            if let Some(value) = (self.mapper)(entry) {
                chunk.push(value);
            } else if chunk.is_empty() {
                first_key = self.index;
            } else {
                break;
            }
        }
        (!chunk.is_empty()).then_some((first_key, chunk))
    }
}

impl<'a, T, const N: usize> IntoIterator for &'a RingTable<T, N> {
    type Item = <Self::IntoIter as Iterator>::Item;

    type IntoIter = RingTableIter<'a, T, N>;

    fn into_iter(self) -> Self::IntoIter {
        RingTableIter {
            ring_table: self,
            index: self.minimum_index(),
        }
    }
}

impl<T, const N: usize> Drop for RingTable<T, N> {
    fn drop(&mut self) {
        self.clear()
    }
}

pub struct OccupiedEntry<'a, T>(&'a mut MaybeUninit<T>);

impl<'a, T> Deref for OccupiedEntry<'a, T> {
    type Target = T;

    fn deref(&self) -> &Self::Target {
        unsafe { self.0.assume_init_ref() }
    }
}

impl<'a, T> DerefMut for OccupiedEntry<'a, T> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        unsafe { self.0.assume_init_mut() }
    }
}

impl<'a, T> OccupiedEntry<'a, T> {
    pub fn modify<F>(&mut self, f: F)
    where
        F: FnOnce(T) -> T,
    {
        let value = unsafe { self.0.assume_init_read() };
        self.0.write(f(value));
    }
    pub fn into_mut(self) -> &'a mut T {
        unsafe { self.0.assume_init_mut() }
    }
}

pub struct VacantEntry<'a, T, const N: usize> {
    ring_table: &'a mut RingTable<T, N>,
    key: usize,
}

impl<'a, T, const N: usize> VacantEntry<'a, T, N> {
    pub fn insert_fill<F>(self, value: T, mut fill: F) -> &'a mut T
    where
        F: FnMut(usize) -> T,
    {
        for k in self.ring_table.end..self.key {
            self.ring_table.push(fill(k));
        }
        self.ring_table.push(value)
    }
    pub fn insert(self, value: T) -> &'a mut T
    where
        T: Default,
    {
        self.insert_fill(value, |_| Default::default())
    }
    pub fn fill<F>(self, mut fill: F) -> &'a mut T
    where
        F: FnMut(usize) -> T,
    {
        for k in self.ring_table.end..self.key {
            self.ring_table.push(fill(k));
        }
        self.ring_table.push(fill(self.key))
    }
}

pub enum Entry<'a, T, const N: usize> {
    Vacant(VacantEntry<'a, T, N>),
    Occupied(OccupiedEntry<'a, T>),
    Stale,
}

impl<T, const N: usize> RingTable<T, N> {
    pub fn new() -> Self {
        Self {
            end: 0,
            entries: from_fn(|_| MaybeUninit::uninit()),
        }
    }
    pub fn minimum_index(&self) -> usize {
        if self.end < N { 0 } else { self.end - N }
    }
    pub fn end(&self) -> usize {
        self.end
    }
    pub fn last_index(&self) -> Option<usize> {
        if self.end > 0 {
            Some(self.end - 1)
        } else {
            None
        }
    }
    pub fn last(&self) -> Option<(usize, &T)> {
        let key = self.last_index()?;
        Some((key, unsafe { self.get_unchecked(key) }))
    }
    pub fn clear(&mut self) {
        unsafe {
            for entry in self.entries.iter_mut().take(self.end) {
                entry.assume_init_drop();
            }
        }
        self.end = 0;
    }
    pub unsafe fn get_unchecked(&self, key: usize) -> &T {
        unsafe { self.entries[key % N].assume_init_ref() }
    }
    pub unsafe fn get_mut_unchecked(&mut self, key: usize) -> &mut T {
        unsafe { self.entries[key % N].assume_init_mut() }
    }
    pub fn get(&self, key: usize) -> Option<&T> {
        if key >= self.end {
            None
        } else if self.end - key > N {
            None
        } else {
            unsafe { Some(self.get_unchecked(key)) }
        }
    }
    pub fn entry(&mut self, key: usize) -> Entry<'_, T, N> {
        if key >= self.end {
            Entry::Vacant(VacantEntry {
                ring_table: self,
                key,
            })
        } else if self.end - key < N {
            Entry::Occupied(OccupiedEntry(&mut self.entries[key % N]))
        } else {
            Entry::Stale
        }
    }
    pub fn get_mut(&mut self, key: usize) -> Option<&mut T>
    where
        T: Default,
    {
        self.get_mut_fill(key, |_| Default::default())
    }
    pub fn get_mut_fill<F>(&mut self, key: usize, fill: F) -> Option<&mut T>
    where
        F: FnMut(usize) -> T,
    {
        match self.entry(key) {
            Entry::Vacant(entry) => Some(entry.fill(fill)),
            Entry::Occupied(entry) => Some(entry.into_mut()),
            Entry::Stale => None,
        }
    }
    pub fn insert<F>(&mut self, key: usize, value: T, join: F)
    where
        T: Default,
        F: FnMut(T, T) -> T,
    {
        self.insert_fill(key, value, join, |_| Default::default())
    }
    pub fn insert_fill<F, G>(&mut self, key: usize, value: T, mut join: F, fill: G)
    where
        F: FnMut(T, T) -> T,
        G: FnMut(usize) -> T,
    {
        match self.entry(key) {
            Entry::Vacant(entry) => {
                entry.insert_fill(value, fill);
            }
            Entry::Occupied(mut entry) => {
                entry.modify(|old_value| join(old_value, value));
            }
            Entry::Stale => {}
        }
    }
    pub fn replace(&mut self, key: usize, value: T)
    where
        T: Default,
    {
        self.insert(key, value, |_, x| x)
    }
    pub fn push(&mut self, value: T) -> &mut T {
        let entry = &mut self.entries[self.end % N];
        if self.end >= N {
            unsafe {
                entry.assume_init_drop();
            }
        }
        entry.write(value);
        self.end += 1;
        unsafe { entry.assume_init_mut() }
    }
    pub fn to_vec(&self) -> Vec<(usize, T)>
    where
        T: Clone,
    {
        self.into_iter().map(|(k, v)| (k, v.clone())).collect()
    }
    pub fn map_chunks<F, U>(
        &self,
        chunk_size: usize,
        mapper: F,
    ) -> RingTableMapChunksIter<'_, T, N, F, U>
    where
        F: FnMut(&T) -> Option<U>,
    {
        RingTableMapChunksIter {
            ring_table: self,
            index: self.minimum_index(),
            chunk_size,
            mapper,
        }
    }
    pub fn iter_from(&self, index: usize) -> RingTableIter<'_, T, N> {
        RingTableIter {
            ring_table: self,
            index: self.minimum_index().max(index),
        }
    }
}

#[cfg(test)]
#[test]
fn ring_table_test() {
    let mut t = RingTable::<String, 7>::new();
    t.insert(3, "3".to_string(), |x, y| x + &y);
    t.insert(3, "3".to_string(), |x, y| x + &y);
    *t.get_mut(3).unwrap() += "test";
    for i in 4..10 {
        t.push(format!("{i}"));
    }

    assert_eq!(
        t.to_vec(),
        [
            (3, "33test".to_string()),
            (4, "4".to_string()),
            (5, "5".to_string()),
            (6, "6".to_string()),
            (7, "7".to_string()),
            (8, "8".to_string()),
            (9, "9".to_string())
        ]
    );

    t.replace(12, "12".to_string());
    assert_eq!(
        t.to_vec(),
        [
            (6, "6".to_string()),
            (7, "7".to_string()),
            (8, "8".to_string()),
            (9, "9".to_string()),
            (10, "".to_string()),
            (11, "".to_string()),
            (12, "12".to_string())
        ]
    );

    t.replace(11, "11".to_string());
    let t = t.clone();

    assert_eq!(
        t.map_chunks(2, |x| (!x.is_empty()).then_some(x.clone()))
            .collect::<Vec<_>>(),
        [
            (6, vec!["6".to_string(), "7".to_string()]),
            (8, vec!["8".to_string(), "9".to_string()]),
            (11, vec!["11".to_string(), "12".to_string()])
        ]
    );
}
