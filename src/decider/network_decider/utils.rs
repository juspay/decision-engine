/// Implements the `ToSql` and `FromSql` traits on a type to allow it to be serialized/deserialized
/// to/from TEXT data in MySQL using `ToString`/`FromStr`.
#[macro_export]
macro_rules! impl_to_sql_from_sql_text_mysql {
    ($type:ty) => {
        impl ::diesel::serialize::ToSql<::diesel::sql_types::Text, ::diesel::mysql::Mysql>
            for $type
        {
            fn to_sql<'b>(
                &'b self,
                out: &mut ::diesel::serialize::Output<'b, '_, ::diesel::mysql::Mysql>,
            ) -> ::diesel::serialize::Result {
                use std::io::Write;
                out.write_all(self.to_string().as_bytes())?;
                Ok(::diesel::serialize::IsNull::No)
            }
        }

        impl ::diesel::deserialize::FromSql<::diesel::sql_types::Text, ::diesel::mysql::Mysql>
            for $type
        {
            fn from_sql(
                value: ::diesel::mysql::MysqlValue<'_>,
            ) -> ::diesel::deserialize::Result<Self> {
                use core::str::FromStr;
                let s = ::core::str::from_utf8(value.as_bytes())?;
                <$type>::from_str(s).map_err(|_| "Unrecognized enum variant".into())
            }
        }
    };
}
#[macro_export]
macro_rules! impl_to_sql_from_sql_text_pg {
    ($type:ty) => {
        impl ::diesel::serialize::ToSql<::diesel::sql_types::Text, ::diesel::pg::Pg> for $type {
            fn to_sql<'b>(
                &'b self,
                out: &mut ::diesel::serialize::Output<'b, '_, ::diesel::pg::Pg>,
            ) -> ::diesel::serialize::Result {
                use std::io::Write;
                out.write_all(self.to_string().as_bytes())?;
                Ok(::diesel::serialize::IsNull::No)
            }
        }

        impl ::diesel::deserialize::FromSql<::diesel::sql_types::Text, ::diesel::pg::Pg> for $type {
            fn from_sql(value: ::diesel::pg::PgValue<'_>) -> ::diesel::deserialize::Result<Self> {
                use core::str::FromStr;
                let s = ::core::str::from_utf8(value.as_bytes())?;
                <$type>::from_str(s).map_err(|_| "Unrecognized enum variant".into())
            }
        }
    };
}
