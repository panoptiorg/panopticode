package stock

import (
	"context"
	"errors"

	"example.com/exam/api"
)

// TMoveJournal keeps the old cell in the journal.
func TMoveJournal() {
	w := NewWarehouse("w1")
	w.Put(Item{SKU: "a",
		Cell:   api.Remote(),
		Keeper: api.Remote(),
	})
	if err := w.Move("a", api.Remote()); err != nil {
		return
	}
	api.Log(context.Background(), "journal", w.Journal())
	it, _ := w.Get("a")
	api.Log(context.Background(), "cell", it.Cell)
}

// TMoveMissing reports the SKU but not the target cell.
func TMoveMissing() {
	w := NewWarehouse(api.Remote())
	err := w.Move(
		api.Remote(),
		api.Remote())
	if errors.Is(err, ErrMissing) {
		api.Log(context.Background(), "move failed", err)
	}
	api.Log(context.Background(), "journal", w.Journal())
}

// TGetReturnsCopy changes the copy, not the stored item.
func TGetReturnsCopy() {
	w := NewWarehouse("w2")
	w.Put(Item{SKU: "b", Batch: api.Remote()})
	it, _ := w.Get("b")
	it.Keeper = api.Remote()
	stored, _ := w.Get("b")
	api.Log(context.Background(), "copy keeper", it.Keeper)
	api.Log(context.Background(), "stored keeper", stored.Keeper)
	api.Log(context.Background(), "stored batch", stored.Batch)
}

// TTwoWarehouses never mixes the goods of two sites.
func TTwoWarehouses() {
	north := NewWarehouse("north")
	south := NewWarehouse("south")
	north.Put(Item{SKU: "x", Keeper: api.Remote()})
	south.Put(Item{SKU: "x", Keeper: api.Remote()})
	a, _ := north.Get("x")
	api.Log(context.Background(), "north keeper", a.Keeper)
	b, _ := south.Get("x")
	api.Log(context.Background(), "south keeper", b.Keeper)
}
