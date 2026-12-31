//! One application, `app.rs`, over the output of both generators.
#![deny(warnings)]
#![cfg_attr(not(test), allow(dead_code, unused_imports))]

macro_rules! packages {
    ($dir:literal) => {
        pub mod acme {
            pub mod common {
                pub mod v1 {
                    include!(concat!(env!("OUT_DIR"), "/", $dir, "/acme.common.v1.rs"));
                }
            }
            pub mod orders {
                pub mod v1 {
                    include!(concat!(env!("OUT_DIR"), "/", $dir, "/acme.orders.v1.rs"));
                }
            }
        }
        include!(concat!(env!("OUT_DIR"), "/", $dir, "/_.rs"));
    };
}

/// The application with tonic-prost-build.
pub mod with_prost {
    /// Generated code below a module of the application.
    pub mod pb {
        packages!("prost");
    }
    pub mod defaults {
        packages!("prost_defaults");
    }
    include!("app.rs");

    fn order(id: &str) -> Order {
        Order {
            id: id.into(),
            ..Default::default()
        }
    }
    fn request(id: &str) -> GetOrderRequest {
        GetOrderRequest { id: id.into() }
    }
    fn id(order: &Order) -> String {
        order.id.clone()
    }
    fn requested(request: &GetOrderRequest) -> String {
        request.id.clone()
    }
    fn money(units: i64) -> Money {
        Money { units }
    }
    fn units(money: &Money) -> i64 {
        money.units
    }
}

/// The application with pbrs.
pub mod with_pbrs {
    use pbrs::proto;

    /// Generated code below a module of the application.
    pub mod pb {
        packages!("pbrs");
    }
    pub mod defaults {
        packages!("pbrs_defaults");
    }
    /// The file that includes every package, also below a module.
    pub mod registry {
        include!(concat!(env!("OUT_DIR"), "/pbrs/mod.rs"));
    }
    include!("app.rs");

    fn order(id: &str) -> Order {
        proto!(Order { id: id })
    }
    fn request(id: &str) -> GetOrderRequest {
        proto!(GetOrderRequest { id: id })
    }
    fn id(order: &Order) -> String {
        order.id().to_string()
    }
    fn requested(request: &GetOrderRequest) -> String {
        request.id().to_string()
    }
    fn money(units: i64) -> Money {
        proto!(Money { units: units })
    }
    fn units(money: &Money) -> i64 {
        money.units()
    }

    #[test]
    fn messages_refer_to_other_packages() {
        use pb::acme::orders::v1::order::{Line, PaymentOneof};
        let order = proto!(Order {
            status: pb::acme::orders::v1::OrderStatus::Open,
            lines: [Line {
                price: Money { units: 3 }
            }],
            credit: Money { units: 4 },
            created_at: __ { seconds: 5 },
        });
        assert_eq!(order.lines().iter().next().unwrap().price().units(), 3);
        assert!(matches!(order.payment(), PaymentOneof::Credit(m) if m.units() == 4));
        let created: pbrs::wkt::TimestampView<'_> = order.created_at();
        assert_eq!(created.seconds(), 5);
        assert_eq!(
            proto!(pb::Plain {
                money: __ { units: 6 }
            })
            .money()
            .units(),
            6
        );
        assert!(!registry::acme::orders::v1::Order::new().has_created_at());
    }
}
