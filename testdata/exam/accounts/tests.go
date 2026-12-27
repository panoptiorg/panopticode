package accounts

import (
	"errors"
	"sort"
	"strings"

	"example.com/exam/accounts/bank"
	"example.com/exam/accounts/repo"
	"example.com/exam/api"
)

func rub(n int) bank.Money { return bank.Money{Units: n, Currency: "RUB"} }

func TTransferPurposeInLedger() {
	s := NewService()
	s.Open(bank.Account{Number: "40-1", Owner: api.Remote(), Balance: rub(100)})
	s.Open(bank.Account{Number: "40-2", Owner: api.Remote()})
	s.Open(bank.Account{Number: "40-3", Owner: api.Remote()})
	purpose := api.Remote()
	if err := s.Transfer("40-1", "40-2", rub(10), purpose); err != nil {
		return
	}
	api.Log(nil, "ledger of receiver", s.ledger.Of("40-2"))
	api.Log(nil, "ledger of bystander", s.ledger.Of("40-3"))
	dst, err := s.accounts.Get("40-2")
	if err != nil {
		return
	}
	api.Log(nil, "receiver", dst.Owner, dst.Balance)
}

func TInsufficientFunds() {
	s := NewService()
	from := api.Remote()
	s.Open(bank.Account{Number: from, Owner: api.Remote(),
		Alias: api.Remote(), Balance: rub(5)})
	s.Open(bank.Account{Number: "40-9"})
	err := s.Transfer(from, "40-9", rub(50), api.Remote())
	var fe *bank.FundsError
	if errors.Is(err, bank.ErrFunds) && errors.As(err, &fe) {
		api.Log(nil, "not enough money", err)
		api.Log(nil, "account at failure", fe.Account)
		api.Log(nil, "needed", fe.Need)
	}
}

func TFrozenAccount() {
	s := NewService()
	s.Open(bank.Account{
		Number:  "40-4",
		Owner:   api.Remote(),
		State:   bank.Frozen,
		Reason:  api.Remote(),
		Balance: rub(500),
	})
	s.Open(bank.Account{Number: "40-5"})
	err := s.Transfer("40-4", "40-5", rub(1), api.Remote())
	if errors.Is(err, bank.ErrFrozen) {
		api.Log(nil, "blocked", err.Error())
		api.Log(nil, "history of blocked", s.ledger.Of("40-4"))
	}
}

func TMissingAccount() {
	s := NewService()
	target := api.Remote()
	note := api.Remote()
	s.Open(bank.Account{Number: "40-6", Balance: rub(10), Owner: note})
	err := s.Transfer("40-6", target, rub(1), "gift")
	var nf *repo.NotFound
	if errors.As(err, &nf) {
		api.Log(nil, "missing record", *nf)
		api.Log(nil, "missing kind", nf.Kind, errors.Is(err, repo.ErrMissing))
	}
}

func TSortedDirectory() {
	s := NewService()
	s.Open(bank.Account{Number: "2", Owner: api.Remote(),
		Alias: api.Remote()})
	s.Open(bank.Account{Number: "1", Owner: api.Remote(),
		Alias: api.Remote()})
	all := s.accounts.All()
	api.Log(nil, "first owner", all[0].Owner)
	aliases := make([]string, 0, len(all))
	for _, a := range all {
		aliases = append(aliases, strings.ToUpper(a.Alias))
	}
	sort.Strings(aliases)
	api.Log(nil, "aliases", strings.Join(aliases, ","))
}

type statementLine struct {
	Counterparty string
	Purpose      string
	Sum          string
}

func statement(entries []bank.Entry, own string) []statementLine {
	var out []statementLine
	for _, e := range entries {
		other := e.From
		if e.From == own {
			other = e.To
		}
		out = append(out, statementLine{Counterparty: other, Purpose: e.Purpose, Sum: e.Amount.String()})
	}
	return out
}

func TStatementCounterparty() {
	ledger := &bank.Ledger{}
	own := api.Remote()
	ledger.Add(
		bank.Entry{From: own, To: api.Remote(), Amount: rub(3), Purpose: "rent"},
		bank.Entry{From: "payroll", To: own, Amount: rub(9), Purpose: api.Remote()},
	)
	lines := statement(ledger.Of(own), own)
	api.Log(nil, "outgoing", lines[0])
	api.Log(nil, "incoming counterparty", lines[1].Counterparty)
	api.Log(nil, "incoming purpose", lines[1].Purpose)
}

type alias struct {
	repo *repo.Repo[bank.Account]
}

func (a alias) Rename(number, to string) (before bank.Account, err error) {
	before, err = a.repo.Get(number)
	if err != nil {
		return
	}
	after := before
	after.Alias = to
	a.repo.Put(after)
	return
}

func TRenameKeepsSnapshot() {
	r := repo.New[bank.Account]("account")
	r.Put(bank.Account{Number: "7", Alias: api.Remote()})
	before, err := alias{repo: r}.Rename("7", api.Remote())
	if err != nil {
		return
	}
	after, err := r.Get("7")
	if err != nil {
		return
	}
	api.Log(nil, "old alias", before.Alias)
	api.Log(nil, "new alias", after.Alias)
}

type transferCommand struct {
	from, to, purpose string
	amount            int
}

func TBatchContinuesOnError() {
	s := NewService()
	s.Open(bank.Account{Number: "a", Balance: rub(100)})
	s.Open(bank.Account{Number: "b"})
	batch := []transferCommand{
		{from: "a", to: "b", purpose: api.Remote(), amount: 40},
		{from: "a", to: "b", purpose: api.Remote(), amount: 400},
		{from: "a", to: api.Remote(), purpose: "fee", amount: 1},
	}
	var failed []error
	var done []string
	for _, c := range batch {
		if err := s.Transfer(c.from, c.to, rub(c.amount), c.purpose); err != nil {
			failed = append(failed, err)
			continue
		}
		done = append(done, c.purpose)
	}
	api.Log(nil, "executed", done)
	api.Log(nil, "failed", errors.Join(failed...))
}
