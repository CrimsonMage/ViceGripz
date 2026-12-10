//! An outfit's **appearance bag**: the properties of every outfit walked
//! and of every item worn with its parents, merged (the evaluator's feed
//! 64, J1 step 5; the title applies the bag to the ped at `0x1427bedf0`,
//! READ there). The walk:
//!
//! - an outfit's own properties and weights, then its parts in order: a
//!   part whose key is an outfit is walked as one (READ), else it is an
//!   item;
//! - an item's properties, then its parents', nearest first (READ); the
//!   state worn (the part's state key) is the first of the chain's
//!   states with that key, and its own properties join too (inferred:
//!   they are of the same map type);
//! - an outfit's parent is walked after its parts (inferred: the field
//!   is named a parent as the item's is).
//!
//! A property named twice keeps every value once, in the order met
//! (READ for the skin layer presets, which come in lists of a dozen;
//! which of two single values the title keeps is not traced: the first
//! met is the one read, inferred).

use std::collections::HashSet;

use super::catalogue::{Catalogue, ItemState};
use super::records::{Properties, Weights};

/// How deep outfits and items nest at most (a guard against loops).
const MOST_DEPTH: usize = 16;

/// An item worn: its key, its category (its own or the nearest
/// parent's), the state worn (the item's or a parent's), and the
/// properties of its chain and state merged.
#[derive(Debug, Clone, PartialEq)]
pub struct Worn {
    pub item: u32,
    pub category: u32,
    pub state: Option<ItemState>,
    pub properties: Properties,
}

/// An outfit's bag.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Bag {
    pub properties: Properties,
    pub weights: Weights,
    /// The items worn, in the walk's order.
    pub worn: Vec<Worn>,
    /// Outfits walked, the first the one asked for.
    pub outfits: Vec<u32>,
    /// Keys of parts or parents the catalogue does not hold.
    pub unknown: Vec<u32>,
}

impl Bag {
    /// The first value of the property `name`.
    pub fn first(&self, name: u32) -> Option<u32> {
        self.values(name).first().copied()
    }

    /// The values of the property `name`.
    pub fn values(&self, name: u32) -> &[u32] {
        self.properties.iter().find(|(n, _)| *n == name).map_or(&[], |(_, v)| v.as_slice())
    }

    /// The values of the weight `name`.
    pub fn weight_values(&self, name: u32) -> &[i32] {
        self.weights.iter().find(|(n, _)| *n == name).map_or(&[], |(_, v)| v.as_slice())
    }

    /// The first value of the property `name` of the first item worn of
    /// the category `category` (its chain and state).
    pub fn of_category(&self, category: u32, name: u32) -> Option<u32> {
        let worn = self.worn.iter().find(|w| w.category == category)?;
        worn.properties.iter().find(|(n, _)| *n == name).and_then(|(_, v)| v.first().copied())
    }

    /// The asset keys of the drawables the worn states name.
    pub fn drawables(&self) -> impl Iterator<Item = u64> + '_ {
        self.worn.iter().filter_map(|w| w.state.as_ref()).map(|s| s.drawable).filter(|&d| d != 0)
    }
}

/// Merges `from` into `into`: a new name appended, a known one's values
/// that are new appended to its own.
fn merge<T: Copy + PartialEq>(into: &mut Vec<(u32, Vec<T>)>, from: &[(u32, Vec<T>)]) {
    for (name, values) in from {
        match into.iter_mut().find(|(n, _)| n == name) {
            Some((_, kept)) => kept.extend(values.iter().filter(|v| !kept.contains(v)).copied().collect::<Vec<_>>()),
            None => into.push((*name, values.clone())),
        }
    }
}

impl Catalogue {
    /// The bag of the outfit `outfit`.
    pub fn bag(&self, outfit: u32) -> Bag {
        let mut bag = Bag::default();
        let mut seen = HashSet::new();
        self.walk_outfit(outfit, 0, &mut seen, &mut bag);
        bag
    }

    fn walk_outfit(&self, key: u32, depth: usize, seen: &mut HashSet<u32>, bag: &mut Bag) {
        if depth > MOST_DEPTH || !seen.insert(key) {
            return;
        }
        let Some(outfit) = self.outfits.get(&key) else {
            bag.unknown.push(key);
            return;
        };
        bag.outfits.push(key);
        merge(&mut bag.properties, &outfit.properties);
        merge(&mut bag.weights, &outfit.weights);
        for part in &outfit.parts {
            if self.outfits.contains_key(&part.key) {
                self.walk_outfit(part.key, depth + 1, seen, bag);
            } else {
                self.walk_item(part.key, part.state, bag);
            }
        }
        if outfit.parent != 0 && self.outfits.contains_key(&outfit.parent) {
            self.walk_outfit(outfit.parent, depth + 1, seen, bag);
        }
    }

    fn walk_item(&self, key: u32, state: u32, bag: &mut Bag) {
        let Some(first) = self.items.get(&key) else {
            bag.unknown.push(key);
            return;
        };
        let mut worn = Worn { item: key, category: first.category, state: None, properties: Vec::new() };
        let mut next = Some(first);
        for _ in 0..MOST_DEPTH {
            let Some(item) = next else {
                break;
            };
            merge(&mut worn.properties, &item.properties);
            merge(&mut bag.weights, &item.weights);
            if worn.category == 0 {
                worn.category = item.category;
            }
            if worn.state.is_none() {
                worn.state = item.states.iter().find(|s| s.key == state).cloned();
            }
            next = (item.parent != 0).then(|| self.items.get(&item.parent)).flatten();
        }
        if let Some(state) = &worn.state {
            merge(&mut worn.properties, &state.properties);
        }
        merge(&mut bag.properties, &worn.properties);
        bag.worn.push(worn);
    }
}
