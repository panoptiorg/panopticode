package orders2

import (
	"context"
	"encoding/json"
	"fmt"
	"io"
	"strings"

	"example.com/exam/api"
	"example.com/exam/orders2/command"
)

func TAddressCommandUndo() {
	ctx := context.Background()
	o := command.New("o-1", api.Remote())
	inv := &command.Invoker{}
	home := api.Remote()
	work := api.Remote()
	inv.Run(o, &command.SetAddress{Value: home}, &command.SetAddress{Value: work})
	api.Log(ctx, "before", o.Address)
	inv.Back(o)
	api.Log(ctx, "after", o.Address)
	api.Log(ctx, "trail", o.Trail)
	api.Log(ctx, "creator", o.CreatedBy)
}

func TItemsByNameShared() {
	ctx := context.Background()
	o := command.New("o-2", "web")
	inv := &command.Invoker{}
	inv.Run(o, command.AddItem{Name: "Lamp", Qty: 1})
	inv.Run(o, command.AddItem{Name: "Sofa", Qty: 2})
	o.ByName["lamp"].Name = api.Remote()
	o.Comment = api.Remote()
	api.Log(ctx, "first", *o.Items[0])
	api.Log(ctx, "second", *o.Items[1])
}

func TUndoRemovesItem() {
	ctx := context.Background()
	o := command.New("o-3", "api")
	inv := &command.Invoker{}
	inv.Run(o,
		command.AddItem{Name: api.Remote(), Qty: 1},
		command.AddItem{Name: api.Remote(), Qty: 3},
	)
	inv.Back(o)
	for _, it := range o.Items {
		api.Log(ctx, "item", it.Name, it.Qty)
	}
	api.Log(ctx, "trail", o.Trail)
}

func TSharedAuditBetweenCopies() {
	ctx := context.Background()
	o := command.New("o-4", "crm")
	o.Comment = api.Remote()
	clone := *o
	clone.Comment = api.Remote()
	clone.Note("split because %s", api.Remote())
	api.Log(ctx, "original trail", o.Trail)
	api.Log(ctx, "original comment", o.Comment)
	api.Log(ctx, "clone comment", clone.Comment)
}

type shipment interface {
	Cost(o *command.Order) int
	Describe() string
}

type courier struct{ name, phone string }

func (c courier) Cost(o *command.Order) int { return 100 + len(o.Items) }
func (c courier) Describe() string          { return "courier " + c.name }

type pickup struct{ point string }

func (p *pickup) Cost(*command.Order) int { return 0 }
func (p *pickup) Describe() string        { return "pickup at " + p.point }

type contactable interface{ contact() string }

func (c courier) contact() string { return c.phone }

func TShipmentOptions() {
	ctx := context.Background()
	o := command.New("o-5", "app")
	options := []shipment{
		courier{name: api.Remote(), phone: api.Remote()},
		&pickup{point: api.Remote()},
	}
	cheapest := options[0]
	for _, s := range options[1:] {
		if s.Cost(o) < cheapest.Cost(o) {
			cheapest = s
		}
	}
	api.Log(ctx, "chosen", cheapest.Describe())
	for _, s := range options {
		if c, ok := s.(contactable); ok {
			api.Log(ctx, "call", c.contact())
		}
	}
}

func writeReceipt(w io.Writer, o *command.Order, note string) {
	fmt.Fprintf(w, "order %s\n", o.ID)
	for i, it := range o.Items {
		fmt.Fprintf(w, "%d. %s x%d\n", i+1, it.Name, it.Qty)
	}
	if note != "" {
		fmt.Fprintln(w, "note:", note)
	}
}

func TReceiptWriters() {
	ctx := context.Background()
	o := command.New("o-6", api.Remote())
	(&command.Invoker{}).Run(o, command.AddItem{Name: api.Remote(), Qty: 2})
	var customer, warehouse strings.Builder
	writeReceipt(&customer, o, "")
	writeReceipt(&warehouse, o, api.Remote())
	api.Log(ctx, "customer copy", customer.String())
	api.Log(ctx, "warehouse copy", warehouse.String())
	api.Log(ctx, "order id", o.ID)
}

func TImportFromJSON() {
	ctx := context.Background()
	raw := fmt.Sprintf(`{"items":[{"sku":"a","label":%q}],"client":{"name":%q}}`,
		api.Remote(),
		api.Remote())
	var doc map[string]any
	if err := json.Unmarshal([]byte(raw), &doc); err != nil {
		return
	}
	o := command.New("o-7", "import")
	for _, v := range doc["items"].([]any) {
		m := v.(map[string]any)
		o.Items = append(o.Items, &command.Item{Name: m["label"].(string), Qty: 1})
	}
	client, _ := doc["client"].(map[string]any)
	api.Log(ctx, "imported item", o.Items[0].Name)
	api.Log(ctx, "client", client["name"])
	api.Log(ctx, "creator", o.CreatedBy)
}

type observer func(event string)

type bus struct{ subs map[string][]observer }

func (b *bus) on(topic string, f observer) { b.subs[topic] = append(b.subs[topic], f) }

func (b *bus) emit(topic, event string) {
	for _, f := range b.subs[topic] {
		f(event)
	}
}

type mailbox struct{ inbox []string }

func (m *mailbox) take(s string) { m.inbox = append(m.inbox, s) }

func TOrderEventBus() {
	ctx := context.Background()
	b := &bus{subs: map[string][]observer{}}
	buyer := &mailbox{}
	seller := &mailbox{}
	b.on("paid", buyer.take)
	b.on("paid", seller.take)
	b.on("shipped", buyer.take)
	b.emit("paid", api.Remote())
	b.emit("shipped", api.Remote())
	b.emit("cancelled", api.Remote())
	api.Log(ctx, "buyer", buyer.inbox)
	api.Log(ctx, "seller", seller.inbox)
}
