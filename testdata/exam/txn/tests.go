package txn

import (
	"context"
	"errors"
	"strings"

	"example.com/exam/api"
	"example.com/exam/txn/store"
)

func TCommitStoresRow() {
	ctx := context.Background()
	db := store.Open()
	_ = db.WithTx(ctx, func(tx *store.Tx) error {
		tx.Put("1", store.Row{Owner: api.Remote()})
		tx.Put("2", store.Row{Owner: "system"})
		return nil
	})
	r1, _ := db.Row("1")
	r2, _ := db.Row("2")
	api.Log(ctx, "row 1", r1)
	api.Log(ctx, "row 2", r2)
}

func TRollbackDiscards() {
	ctx := context.Background()
	db := store.Open()
	reason := api.Remote()
	memo := api.Remote()
	err := db.WithTx(ctx, func(tx *store.Tx) error {
		tx.Put("1", store.Row{Memo: memo})
		return errors.New("limit exceeded for " + reason)
	})
	r, ok := db.Row("1")
	api.Log(ctx, "tx", err)
	api.Log(ctx, "row", r, ok)
}

func TConflictError() {
	ctx := context.Background()
	db := store.Open()
	insert := func(r store.Row) error {
		return db.WithTx(ctx, func(tx *store.Tx) error { return tx.Insert("acc", r) })
	}
	first := insert(store.Row{Owner: api.Remote()})
	second := insert(store.Row{
		Owner: api.Remote(),
		Memo:  api.Remote(),
	})
	api.Log(ctx, "first", first)
	api.Log(ctx, "second", second)
	api.Log(ctx, "conflict", errors.Is(second, store.ErrConflict))
}

func saveNote(ctx context.Context, note string) {
	if tx := store.From(ctx); tx != nil {
		tx.Note(strings.TrimSpace(note))
	}
}

func TTransactionFromContext() {
	ctx := context.Background()
	db := store.Open()
	kept := api.Remote()
	lost := api.Remote()
	_ = db.InTx(ctx, func(ctx context.Context) error {
		saveNote(ctx, kept)
		return nil
	})
	saveNote(ctx, lost)
	api.Log(ctx, "journal", db.Journal())
}

type ledger struct {
	entries []string
	balance map[string]int
}

func atomically(l *ledger, ops ...func(*ledger) error) error {
	draft := &ledger{entries: append([]string(nil), l.entries...), balance: map[string]int{}}
	for _, op := range ops {
		if err := op(draft); err != nil {
			return err
		}
	}
	*l = *draft
	return nil
}

func entry(text string) func(*ledger) error {
	return func(l *ledger) error {
		l.entries = append(l.entries, text)
		return nil
	}
}

func TComposedOperations() {
	ctx := context.Background()
	l := &ledger{}
	ok := atomically(l, entry(api.Remote()), entry("fee"))
	failed := atomically(l, entry(api.Remote()), func(*ledger) error { return errors.New("no funds") })
	api.Log(ctx, "results", ok, failed)
	api.Log(ctx, "entries", l.entries)
}

func query[T any](ctx context.Context, db *store.DB, f func(tx *store.Tx) (T, error)) (out T, err error) {
	err = db.WithTx(ctx, func(tx *store.Tx) error {
		out, err = f(tx)
		return err
	})
	return out, err
}

func TGenericTxResult() {
	ctx := context.Background()
	db := store.Open()
	v, err := query(ctx, db, func(tx *store.Tx) (store.Row, error) {
		return store.Row{Owner: api.Remote(), Memo: "fresh"}, nil
	})
	if err != nil {
		return
	}
	n, _ := query(ctx, db, func(tx *store.Tx) (int, error) {
		tx.Note(api.Remote())
		return 1, nil
	})
	api.Log(ctx, "owner", v.Owner)
	api.Log(ctx, "memo", v.Memo)
	api.Log(ctx, "count", n)
	api.Log(ctx, "journal", db.Journal())
}

type repo struct{ db *store.DB }

func (r repo) Save(ctx context.Context, id, owner, memo string) error {
	return r.db.WithTx(ctx, func(tx *store.Tx) error {
		tx.Put(id, store.Row{Owner: owner, Memo: memo})
		tx.Note("saved " + id)
		return nil
	})
}

type service struct {
	repo interface {
		Save(ctx context.Context, id, owner, memo string) error
	}
}

func (s service) Create(ctx context.Context, owner, memo string) error {
	return s.repo.Save(ctx, "doc", owner, "[hidden]")
}

func TServiceDropsMemo() {
	ctx := context.Background()
	db := store.Open()
	s := service{repo: repo{db: db}}
	if err := s.Create(ctx,
		api.Remote(),
		api.Remote(),
	); err != nil {
		return
	}
	r, _ := db.Row("doc")
	api.Log(ctx, "owner", r.Owner)
	api.Log(ctx, "memo", r.Memo)
	api.Log(ctx, "journal", db.Journal())
}

func TDeferredAuditAfterCommit() {
	ctx := context.Background()
	db := store.Open()
	actor := api.Remote()
	draft := api.Remote()
	status := draft
	func() {
		defer func(s string) { api.Log(ctx, "status at entry", s) }(status)
		defer func() { api.Log(ctx, "status at exit", status, actor) }()
		_ = db.WithTx(ctx, func(tx *store.Tx) error {
			status = "committed"
			return nil
		})
	}()
}
