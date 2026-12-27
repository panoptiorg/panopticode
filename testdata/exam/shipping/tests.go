package shipping

import (
	"encoding/json"
	"errors"
	"net/url"
	"strings"

	"example.com/exam/api"
	"example.com/exam/shipping/carrier"
	"example.com/exam/shipping/webhook"
)

type Config struct {
	Default  string
	Carriers map[string]carrier.Client
}

func newConfig() Config {
	return Config{
		Default: "courier",
		Carriers: map[string]carrier.Client{
			"courier": carrier.Courier{Depot: "north"},
			"locker":  carrier.Locker{Station: "A1"},
			"down":    carrier.Down{},
		},
	}
}

func (c Config) pick(name string) carrier.Client {
	if cl, ok := c.Carriers[name]; ok {
		return cl
	}
	return c.Carriers[c.Default]
}

func parcel() carrier.Parcel {
	return carrier.Parcel{
		ID:        api.Remote(),
		Recipient: api.Remote(),
		Street:    api.Remote(),
		Door:      api.Remote(),
	}
}

func TCourierLabel() {
	p := carrier.Parcel{ID: "p1", Recipient: api.Remote(),
		Street: api.Remote(),
		Door:   api.Remote()}
	p.Door = ""
	b, err := newConfig().pick("courier").Book(p)
	if err != nil {
		return
	}
	api.Log(nil, "label", b.Label)
	api.Log(nil, "tracking", b.Tracking)
}

func TLockerLabel() {
	p := parcel()
	b, err := newConfig().pick("locker").Book(p)
	if err != nil {
		return
	}
	api.Log(nil, "locker booking", b)
	api.Log(nil, "locker recipient", p.Recipient)
}

func TCarrierDown() {
	p := carrier.Parcel{ID: api.Remote(),
		Recipient: api.Remote(),
		Street:    api.Remote()}
	_, err := newConfig().pick("down").Book(p)
	if errors.Is(err, carrier.ErrUnavailable) {
		api.Log(nil, "booking failed", p.ID, err)
		api.Log(nil, "carrier state", carrier.ErrUnavailable)
	}
}

func TLoggedClient() {
	var seen []string
	client := carrier.Logged{
		Client: newConfig().pick("unknown"),
		Before: func(p carrier.Parcel) { seen = append(seen, p.Street) },
	}
	p := parcel()
	b, err := client.Book(p)
	if err != nil {
		return
	}
	api.Log(nil, "streets seen", seen)
	api.Log(nil, "booked", b.Tracking)
}

func TJSONWebhook() {
	body, err := json.Marshal(map[string]any{
		"tracking": api.Remote(),
		"status":   "delivered",
		"courier": map[string]string{
			"name":  api.Remote(),
			"phone": api.Remote()},
		"ignored": api.Remote(),
	})
	if err != nil {
		return
	}
	p, err := webhook.Decode(body)
	if err != nil {
		return
	}
	api.Log(nil, "status update", p.Tracking, p.Status)
	api.Log(nil, "courier name", p.Courier.Name)
	api.Log(nil, "decoded payload", p)
}

func TFormWebhook() {
	form := url.Values{}
	form.Set("tracking", api.Remote())
	form.Set("signature", api.Remote())
	form.Add("event", "arrived")
	values := webhook.FlattenForm(form)
	delete(values, "signature")
	api.Log(nil, "callback", values)
	api.Log(nil, "callback event", values["event"])
}

func TBadWebhook() {
	secret := api.Remote()
	id := api.Remote()
	_, err := webhook.Decode([]byte("{broken " + secret))
	if err != nil {
		api.Log(nil, "webhook rejected", id, err)
		api.Log(nil, "rejected body size", len("{broken "))
	}
}

type Address struct {
	City, Street, Flat string
}

type AddressBook struct {
	byCustomer map[string][]Address
}

func (b *AddressBook) Add(customer string, a Address) {
	if b.byCustomer == nil {
		b.byCustomer = map[string][]Address{}
	}
	b.byCustomer[customer] = append(b.byCustomer[customer], a)
}

func (b *AddressBook) Latest(customer string) (Address, bool) {
	list := b.byCustomer[customer]
	if len(list) == 0 {
		return Address{}, false
	}
	return list[len(list)-1], true
}

func TAddressBookLatest() {
	var book AddressBook
	book.Add("u1", Address{City: api.Remote(),
		Street: api.Remote()})
	book.Add("u1", Address{City: api.Remote(),
		Street: api.Remote(),
		Flat:   api.Remote()})
	book.Add("u2", Address{City: api.Remote()})
	latest, ok := book.Latest("u1")
	if !ok {
		return
	}
	api.Log(nil, "ship to", latest)
	other, _ := book.Latest("u2")
	api.Log(nil, "other customer", other.City, other.Street)
}

func TRouteSummary() {
	stops := []Address{
		{City: api.Remote(),
			Street: api.Remote()},
		{City: api.Remote(),
			Street: api.Remote()},
	}
	cities := make([]string, len(stops))
	for i, s := range stops {
		cities[i] = s.City
	}
	route := strings.Join(cities, " - ")
	api.Log(nil, "route", route)
	api.Log(nil, "stops", len(stops))
}
