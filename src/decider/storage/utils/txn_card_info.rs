use crate::types::card::txn_card_info::TxnCardInfo;
use crate::types::payment_instrument::{PaymentMethod, PaymentMethodType};

pub fn is_google_pay_txn(tci: TxnCardInfo) -> bool {
    tci.instrument.is(PaymentMethod::Wallet) && tci.instrument.is_type(PaymentMethodType::GooglePay)
}
