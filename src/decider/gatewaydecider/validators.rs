use crate::types::order::udfs::UDFs;
use std::collections::HashMap;
use std::iter::FromIterator;
use std::string::String;

impl FromIterator<(i32, String)> for UDFs {
    fn from_iter<T: IntoIterator<Item = (i32, String)>>(iter: T) -> Self {
        let mut udfs = Self(HashMap::new());
        for (key, value) in iter {
            udfs.0.insert(key, value); // Assuming UDFs has an insert method
        }
        udfs
    }
}
