package ledger

import (
	"errors"
	"fmt"

	"example.com/exam/api"
	"example.com/exam/ledger/es"
)

func TOwnerDirectory() {
	s := es.NewStore()
	d := newDirectory()
	s.Subscribe(d)
	_ = s.Append("acc-1", 0, es.Meta{}, Opened{Owner: api.Remote(),
		Passport: api.Remote()})
	_ = s.Append("acc-2", 0, es.Meta{}, Opened{Owner: api.Remote()})
	api.Log(nil, "owner of acc-1", d.owners["acc-1"])
	api.Log(nil, "directory size", len(d.owners))
}

func TRenameOverrides() {
	s := es.NewStore()
	err := s.Append("a", 0, es.Meta{},
		Opened{Owner: api.Remote(),
			Passport: api.Remote()},
		Deposited{Amount: 5, Memo: "bonus"},
		Renamed{Owner: api.Remote()},
	)
	if err != nil {
		return
	}
	acc := es.Fold(s.Load("a"), Account{}, apply)
	api.Log(nil, "current owner", acc.Owner)
	api.Log(nil, "movements", acc.Balance, acc.Memos)
}

func TStreamsIsolated() {
	s := es.NewStore()
	_ = s.Append("left", 0, es.Meta{}, Deposited{Amount: 1, Memo: api.Remote()})
	_ = s.Append("right", 0, es.Meta{}, Deposited{Amount: 2, Memo: api.Remote()})
	for _, env := range s.Load("right") {
		api.Log(nil, "right event", env.Event)
	}
	left := es.Fold(s.Load("left"), Account{}, apply)
	api.Log(nil, "left balance", left.Balance)
}

func TFilteredSubscription() {
	s := es.NewStore()
	var renames, deposits []string
	s.Subscribe(es.ProjectionFunc(func(e es.Envelope) {
		renames = append(renames, e.Event.(Renamed).Owner)
	}), "renamed")
	s.Subscribe(es.ProjectionFunc(func(e es.Envelope) {
		deposits = append(deposits, e.Event.(Deposited).Memo)
	}), "deposited")
	_ = s.Append("z", 0, es.Meta{},
		Renamed{Owner: api.Remote()},
		Deposited{Memo: api.Remote()},
		Opened{Owner: api.Remote()},
	)
	api.Log(nil, "renames", renames)
	api.Log(nil, "deposit memos", deposits)
}

func TSnapshotThenTail() {
	snapshot := Account{Owner: api.Remote(),
		Passport: api.Remote(), Balance: 10}
	s := es.NewStore()
	_ = s.Append("tail", 0, es.Meta{}, Deposited{Amount: 3, Memo: api.Remote()})
	acc := es.Fold(s.Load("tail"), snapshot, apply)
	api.Log(nil, "statement", acc.Owner, acc.Memos)
	api.Log(nil, "snapshot memos", snapshot.Memos, snapshot.Balance)
}

func TForgetPersonalData() {
	s := es.NewStore()
	d := newDirectory()
	s.Subscribe(d)
	name := api.Remote()
	passport := api.Remote()
	_ = s.Append("p", 0, es.Meta{}, Opened{Owner: name, Passport: passport})
	_ = s.Append("p", 1, es.Meta{}, Deposited{Amount: 1, Memo: api.Remote()}, Forgotten{})
	acc := es.Fold(s.Load("p"), Account{}, apply)
	api.Log(nil, "after erasure", fmt.Sprintf("%+v", acc))
	api.Log(nil, "directory", d.owners)
	api.Log(nil, "raw history", s.Load("p")[0].Event.(Opened).Owner)
}

func TEnvelopeMeta() {
	s := es.NewStore()
	s.Subscribe(es.ProjectionFunc(func(e es.Envelope) {
		api.Log(nil, "trace", e.Meta.Correlation, e.Version)
	}))
	meta := es.Meta{
		Correlation: api.Remote(),
		Author:      api.Remote(),
	}
	_ = s.Append("m", 0, meta, Opened{Owner: api.Remote()})
	first := s.Load("m")[0]
	api.Log(nil, "written by", first.Meta.Author)
}

func TVersionConflict() {
	s := es.NewStore()
	_ = s.Append("c", 0, es.Meta{}, Opened{Owner: api.Remote()})
	err := s.Append("c", 0, es.Meta{}, Renamed{Owner: api.Remote()})
	if errors.Is(err, es.ErrConflict) {
		api.Log(nil, "conflict", err)
	}
	d := newDirectory()
	s.Replay(d)
	api.Log(nil, "replayed", d.owners)
}
