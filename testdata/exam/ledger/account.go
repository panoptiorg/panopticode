package ledger

import "example.com/exam/ledger/es"

type Opened struct{ Owner, Passport string }

func (Opened) Type() string { return "opened" }

type Renamed struct{ Owner string }

func (Renamed) Type() string { return "renamed" }

type Deposited struct {
	Amount int
	Memo   string
}

func (Deposited) Type() string { return "deposited" }

type Forgotten struct{}

func (Forgotten) Type() string { return "forgotten" }

type Account struct {
	Owner    string
	Passport string
	Balance  int
	Memos    []string
}

func apply(a Account, ev es.Event) Account {
	switch e := ev.(type) {
	case Opened:
		a.Owner, a.Passport = e.Owner, e.Passport
	case Renamed:
		a.Owner = e.Owner
	case Deposited:
		a.Balance += e.Amount
		a.Memos = append(a.Memos, e.Memo)
	case Forgotten:
		a.Owner, a.Passport = "", ""
	}
	return a
}

type directory struct{ owners map[string]string }

func newDirectory() *directory { return &directory{owners: map[string]string{}} }

func (d *directory) Apply(e es.Envelope) {
	switch ev := e.Event.(type) {
	case Opened:
		d.owners[e.Stream] = ev.Owner
	case Renamed:
		d.owners[e.Stream] = ev.Owner
	case Forgotten:
		delete(d.owners, e.Stream)
	}
}
