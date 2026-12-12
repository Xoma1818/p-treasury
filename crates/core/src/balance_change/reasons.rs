//! Порядок вариантов определяет порядок расшифровки в интерфейсе.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Reason {
    Opening,
    Investing,
    Rounding,
    Loan,
    Credit,
    TransferOut,
    TransferIn,
    Own,
    Internal,
    Excluded,
    Refund,
    Spread,
    Adjustment,
    Fx,
}

impl Reason {
    pub(super) fn transfer(
        source: &str,
        destination: &str,
        loan: bool,
        rounding: bool,
        outgoing: bool,
        incoming: bool,
    ) -> Self {
        let kinds = [source, destination];
        if rounding {
            Self::Rounding
        } else if loan || kinds.contains(&"debt") {
            Self::Loan
        } else if kinds.contains(&"investment") {
            Self::Investing
        } else if kinds.contains(&"credit") {
            Self::Credit
        } else if outgoing && incoming {
            Self::Internal
        } else if outgoing {
            Self::TransferOut
        } else {
            Self::TransferIn
        }
    }

    pub(super) fn describe(self) -> (&'static str, &'static str, &'static str) {
        match self {
            Self::Opening => (
                "opening",
                "Начальные остатки",
                "Суммы, указанные при открытии счетов в этом периоде. Это уже имевшиеся деньги.",
            ),
            Self::Investing => (
                "investment",
                "Переводы на инвестиции и обратно",
                "Взносы и вывод средств без переоценки портфеля. При выборе обоих счетов видны обе стороны перевода.",
            ),
            Self::Rounding => (
                "rounding",
                "Округления в Инвесткопилку",
                "В покупках осталась цена товара. Разница перечислена на инвестиционный счёт отдельным переводом.",
            ),
            Self::Loan => (
                "loan",
                "Основная сумма долгов и займов",
                "Выдача и возврат основного долга меняют остаток. Проценты учитываются отдельно в доходах или расходах.",
            ),
            Self::Credit => (
                "credit",
                "Переводы по кредитным картам",
                "При погашении долг уменьшается. Покупка уже учтена в день оплаты. Кредитный лимит не входит в остаток.",
            ),
            Self::TransferOut => (
                "transferOut",
                "Переводы на другие свои счета",
                "Деньги ушли на счета вне выборки. Можно добавить их и увидеть обе стороны.",
            ),
            Self::TransferIn => (
                "transferIn",
                "Переводы с других своих счетов",
                "Деньги пришли со счетов вне выборки. Можно добавить их и увидеть обе стороны.",
            ),
            Self::Own => (
                "own",
                "Свои переводы без второй стороны",
                "В журнале есть только одна сторона перевода. Учтено её движение на выбранном счёте.",
            ),
            Self::Internal => (
                "internal",
                "Между выбранными счетами",
                "Показаны обе стороны. В одной валюте они компенсируют друг друга. При обмене валют возможна разница из-за курса.",
            ),
            Self::Excluded => (
                "excluded",
                "Исключено из аналитики",
                "Операции пропущены в доходах и расходах по настройкам операции или категории. В остатке они учтены.",
            ),
            Self::Refund => (
                "refund",
                "Возвраты с другой датой учёта",
                "Остаток меняется при зачислении, а траты уменьшаются на дату учёта возврата.",
            ),
            Self::Spread => (
                "spread",
                "Расходы на несколько месяцев",
                "С карты списана вся покупка. В расходах этого периода учтены только его доли.",
            ),
            Self::Adjustment => (
                "adjustment",
                "Корректировки остатков",
                "Корректировки при сверке изменяют сумму на счёте и не входят в доходы и расходы.",
            ),
            Self::Fx => (
                "fx",
                "Курс и округление",
                "Из изменения валютных остатков по курсам на границах периода вычтены движения по курсам в дни операций.",
            ),
        }
    }
}
