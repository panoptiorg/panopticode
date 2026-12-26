package stock

import (
	"context"
	"strings"
	"sync"

	"example.com/exam/api"
)

type balance struct {
	Site string
	Note string
}

type balanceSource interface {
	balance(sku string) balance
}

type ownSite struct{ note string }

func (o ownSite) balance(string) balance { return balance{Site: "own", Note: o.note} }

type partnerSite struct{ contract string }

func (p partnerSite) balance(sku string) balance { return balance{Site: "partner", Note: "sku " + sku} }

// TParallelBalances asks two sites at once and keeps the order by index.
func TParallelBalances() {
	sources := []balanceSource{
		ownSite{note: api.Remote()},
		partnerSite{contract: api.Remote()},
	}
	sku := api.Remote()
	out := make([]balance, len(sources))
	var wg sync.WaitGroup
	for i, s := range sources {
		wg.Add(1)
		go func() {
			defer wg.Done()
			out[i] = s.balance(sku)
		}()
	}
	wg.Wait()
	api.Log(context.Background(), "own", out[0])
	api.Log(context.Background(), "partner", out[1])
}

// TChannelPipeline passes picking tasks through two stages.
func TChannelPipeline() {
	type task struct {
		Order  string
		Picker string
	}
	in := make(chan task)
	out := make(chan string)
	go func() {
		defer close(in)
		in <- task{
			Order:  api.Remote(),
			Picker: api.Remote(),
		}
		in <- task{Order: "o-2", Picker: api.Remote()}
	}()
	go func() {
		defer close(out)
		for t := range in {
			out <- "order " + t.Order
		}
	}()
	var lines []string
	for l := range out {
		lines = append(lines, l)
	}
	api.Log(context.Background(), "orders", strings.Join(lines, "; "))
	api.Log(context.Background(), "second", lines[1])
}

// TLowStockAlert builds an alert only from the item that runs out.
func TLowStockAlert() {
	items := []Item{
		{SKU: "full", Keeper: api.Remote(), Quantity: 100},
		{SKU: "low", Keeper: api.Remote(), Quantity: 1},
	}
	alerts := make(chan string, len(items))
	for _, it := range items {
		if it.Quantity > 10 {
			continue
		}
		alerts <- it.Keeper
	}
	close(alerts)
	for a := range alerts {
		api.Log(context.Background(), "alert", a)
	}
	api.Log(context.Background(), "checked", len(items), items[0].SKU)
}

type counter struct {
	once  sync.Once
	owner string
}

func (c *counter) claim(who string) {
	c.once.Do(func() { c.owner = who })
}

// TFirstClaimWins lets only the first picker own the task.
func TFirstClaimWins() {
	var c, d counter
	c.claim(api.Remote())
	c.claim(api.Remote())
	d.claim("robot")
	d.claim(api.Remote())
	api.Log(context.Background(), "task one", c.owner)
	api.Log(context.Background(), "task two", d.owner)
}
