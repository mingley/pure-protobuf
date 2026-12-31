//! Conversions from iterators of pairs, shared by both map types.

use crate::internal::Private;
use crate::map::{Map, MapKey, MapMut, MapQuery, MapValue, MapView, MapViewIter};
use crate::proxied::{AsView, IntoProxied, Proxied, View};
use crate::tree_map::{TreeMap, TreeMapMut};

macro_rules! pair_conversions {
    ($map:ident, $mutator:ident) => {
        impl<K, V, I, KI, VI> IntoProxied<$map<K, V>> for I
        where
            K: MapKey,
            V: MapValue,
            I: Iterator<Item = (KI, VI)>,
            KI: MapQuery<K>,
            VI: IntoProxied<V>,
        {
            fn into_proxied(self, _private: Private) -> $map<K, V> {
                let mut map = $map::new();
                map.as_mut().extend(self);
                map
            }
        }

        impl<K, V, KI, VI> Extend<(KI, VI)> for $mutator<'_, K, V>
        where
            K: MapKey,
            V: MapValue,
            KI: MapQuery<K>,
            VI: IntoProxied<V>,
        {
            fn extend<I: IntoIterator<Item = (KI, VI)>>(&mut self, iter: I) {
                for (key, value) in iter {
                    self.insert(key, value);
                }
            }
        }
    };
}

pair_conversions!(Map, MapMut);
pair_conversions!(TreeMap, TreeMapMut);

impl<K: MapKey + Proxied, V: MapValue + Proxied> MapMut<'_, K, V> {
    /// Iterate over the entries.
    pub fn iter(&self) -> MapViewIter<'_, K, V> {
        AsView::as_view(self).iter()
    }
}

impl<'msg, K: MapKey + Proxied, V: MapValue + Proxied> IntoIterator for &MapView<'msg, K, V> {
    type Item = (View<'msg, K>, View<'msg, V>);
    type IntoIter = MapViewIter<'msg, K, V>;
    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

impl<'a, K: MapKey + Proxied, V: MapValue + Proxied> IntoIterator for &'a MapMut<'_, K, V> {
    type Item = (View<'a, K>, View<'a, V>);
    type IntoIter = MapViewIter<'a, K, V>;
    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}
