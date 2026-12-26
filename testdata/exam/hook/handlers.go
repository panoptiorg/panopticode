// Package hook receives callbacks of payment and delivery partners.
package hook

import (
	"context"
	"encoding/json"
	"io"
	"net/http"
	"net/http/httptest"
	"net/url"
	"strings"

	"example.com/exam/api"
	"example.com/exam/hook/event"
	"example.com/exam/hook/middleware"
)

func envelope(kind string, data any) event.Envelope {
	raw, err := json.Marshal(data)
	if err != nil {
		raw = []byte("null")
	}
	return event.Envelope{Type: kind, ID: "evt-" + kind, Data: raw}
}

func TPaidEventRouted() {
	ctx := context.Background()
	bus := event.NewBus()
	bus.On("paid", event.Typed(func(ctx context.Context, p event.Paid) (string, error) {
		api.Log(ctx, "paid", "payer", p.Payer)
		return p.Order, nil
	}))
	bus.On("refunded", event.Typed(func(ctx context.Context, r event.Refunded) (string, error) {
		api.Log(ctx, "refunded", "reason", r.Reason)
		return r.Order, nil
	}))
	order, _ := bus.Dispatch(ctx, envelope("paid", event.Paid{Order: "o-1", Payer: api.Remote()}))
	other, _ := bus.Dispatch(ctx, envelope("refunded", event.Refunded{Order: api.Remote(), Reason: "broken"}))
	api.Log(ctx, "handled", "paid order", order)
	api.Log(ctx, "handled", "refunded order", other)
}

func TUnknownTypeError() {
	ctx := context.Background()
	bus := event.NewBus()
	e := event.Envelope{
		Type:      "ping",
		ID:        api.Remote(),
		Signature: api.Remote(),
	}
	_, err := bus.Dispatch(ctx, e)
	api.Log(ctx, "dropped", "err", err)
	api.Log(ctx, "dropped", "type", e.Type)
}

func deliveryHandler(w http.ResponseWriter, r *http.Request) {
	ctx := r.Context()
	body, err := io.ReadAll(r.Body)
	if err != nil {
		w.WriteHeader(http.StatusBadRequest)
		return
	}
	var msg struct {
		Courier string `json:"courier"`
		Address string `json:"address"`
	}
	if err := json.Unmarshal(body, &msg); err != nil {
		http.Error(w, "bad json", http.StatusBadRequest)
		return
	}
	api.Log(ctx, "delivery update", "courier", msg.Courier, "request", middleware.RequestIDFrom(ctx))
	w.Header().Set("X-Partner", middleware.PartnerFrom(ctx))
	io.WriteString(w, "accepted "+msg.Address)
}

func TDeliveryCallback() {
	ctx := context.Background()
	courier := api.Remote()
	address := api.Remote()
	body, _ := json.Marshal(map[string]string{"courier": courier, "address": address})
	req := httptest.NewRequest(http.MethodPost, "/delivery", strings.NewReader(string(body)))
	req.Header.Set("X-Request-Id", "req-5")
	rec := httptest.NewRecorder()
	h := middleware.RequestID(middleware.Partner("fleet", http.HandlerFunc(deliveryHandler)))
	h.ServeHTTP(rec, req)
	api.Log(ctx, "reply", "body", rec.Body.String())
	api.Log(ctx, "reply", "partner", rec.Header().Get("X-Partner"), "code", rec.Code)
}

func TFormCallback() {
	ctx := context.Background()
	form := url.Values{}
	form.Set("msisdn", api.Remote())
	form.Set("pin", api.Remote())
	form.Set("status", "delivered")
	req := httptest.NewRequest(http.MethodPost, "/sms/status", strings.NewReader(form.Encode()))
	req.Header.Set("Content-Type", "application/x-www-form-urlencoded")
	mux := http.NewServeMux()
	mux.HandleFunc("POST /sms/{kind}", func(w http.ResponseWriter, r *http.Request) {
		if err := r.ParseForm(); err != nil {
			return
		}
		api.Log(r.Context(), "sms callback", "from", r.PostFormValue("msisdn"))
		api.Log(r.Context(), "sms callback", "kind", r.PathValue("kind"), "status", r.FormValue("status"))
	})
	mux.ServeHTTP(httptest.NewRecorder(), req)
	form.Del("pin")
	api.Log(ctx, "replayable form", "form", form)
}

func TQueryToken() {
	ctx := context.Background()
	token := api.Remote()
	ref := api.Remote()
	q := url.Values{"token": {token}, "ref": {ref}}
	req := httptest.NewRequest(http.MethodGet, "/verify?"+q.Encode(), nil)
	got := req.URL.Query()
	api.Log(ctx, "verify", "ref", got.Get("ref"))
	got.Set("token", "redacted")
	api.Log(ctx, "verify", "query", got)
}

func TPanicBecomesAnswer() {
	ctx := context.Background()
	secret := api.Remote()
	detail := api.Remote()
	h := middleware.Recover(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if r.Header.Get("X-Signature") != secret {
			panic("bad signature from " + r.Header.Get("X-Sender"))
		}
		w.WriteHeader(http.StatusNoContent)
	}))
	req := httptest.NewRequest(http.MethodPost, "/cb", nil)
	req.Header.Set("X-Sender", detail)
	rec := httptest.NewRecorder()
	h.ServeHTTP(rec, req)
	api.Log(ctx, "callback answer", "body", rec.Body.String())
	api.Log(ctx, "callback answer", "code", rec.Code)
}

type statusStore struct {
	last    map[string]string
	history []string
}

func (s *statusStore) apply(order, status string) (previous string) {
	previous = s.last[order]
	s.last[order] = status
	s.history = append(s.history, order)
	return
}

func TRepeatedDelivery() {
	ctx := context.Background()
	store := &statusStore{last: map[string]string{}}
	first := api.Remote()
	second := api.Remote()
	p0 := store.apply("o-7", first)
	p1 := store.apply("o-7", second)
	p2 := store.apply("o-8", "queued")
	api.Log(ctx, "before first", "status", p0)
	api.Log(ctx, "before second", "status", p1)
	api.Log(ctx, "other order", "status", p2+store.last["o-8"])
	api.Log(ctx, "current", "status", store.last["o-7"])
	api.Log(ctx, "history", "orders", store.history)
}

type verifier struct {
	expected string
	audit    func(reason string)
}

func (v verifier) accept(e event.Envelope) bool {
	if e.Signature != v.expected {
		v.audit("signature mismatch for " + e.ID)
		return false
	}
	return true
}

func TSignatureAudit() {
	ctx := context.Background()
	var reasons []string
	v := verifier{expected: api.Remote(), audit: func(r string) { reasons = append(reasons, r) }}
	e := envelope("paid", nil)
	e.ID = api.Remote()
	e.Signature = api.Remote()
	ok := v.accept(e)
	api.Log(ctx, "audit", "reasons", reasons)
	api.Log(ctx, "audit", "accepted", ok, "type", e.Type)
}
