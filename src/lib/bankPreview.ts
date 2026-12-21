import type { BankMatch, BankScreen } from "./guidance";
import { invoke } from "./reconciledEdit";
import type { TxnJump } from "./store";

export interface LinkedRefund {
  id: string;
  ids: string[];
  accountId: string;
  date: string;
  payee: string;
  amount: number;
  currency: string;
  bankFlag: boolean | null;
  reason: string;
  blocked: string | null;
  purchaseId: string;
  purchaseAccountId: string;
  purchaseDate: string;
  purchasePayee: string;
  purchaseCurrency: string;
  purchase: number;
  remaining: number;
  after: number;
}

export interface BankTotals {
  expense: number;
  income: number;
  afterExpense: number;
  missing: string[];
}

export interface BankPreview {
  result: BankMatch;
  withTransfers: BankTotals;
  withoutTransfers: BankTotals;
  afterGap: number;
  refunds: LinkedRefund[];
  revision: string;
}

export interface BankOrigin {
  generation: number;
  section: "home" | "transactions";
  journal?: TxnJump;
  input: BankScreen;
  cost: string;
  received: string;
  selected: string[];
  source: string;
  scrollTop: number;
  returning?: boolean;
}

export const bankPreviewApi = {
  previewBankRefunds: (input: BankScreen, selected: string[]) =>
    invoke<BankPreview>("preview_bank_refunds", { input, selected }),
  confirmBankRefunds: (input: BankScreen, selected: string[], revision: string) =>
    invoke<void>("confirm_bank_refunds", { input, selected, revision }),
};
