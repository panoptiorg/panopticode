package httpmw

import (
	"context"
	"encoding/json"
	"errors"
	"io"
	"net/http"
	"net/http/httptest"
	"strings"

	"example.com/exam/api"
	"example.com/exam/httpmw/reqctx"
)

func serve(h http.Handler, r *http.Request) *httptest.ResponseRecorder {
	w := httptest.NewRecorder()
	h.ServeHTTP(w, r)
	return w
}

func TRequestIDThroughContext() {
	h := Chain(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		api.Log(r.Context(), "handling", "request_id", reqctx.RequestID(r.Context()))
		api.Log(r.Context(), "tenant", "tenant", reqctx.Tenant(r.Context()))
	}), RequestID)
	r := httptest.NewRequest(http.MethodGet, "/orders", nil)
	r.Header.Set("X-Request-ID", api.Remote())
	r.Header.Set("X-Tenant", api.Remote())
	serve(h, r)
}

func TTwoContextKeys() {
	h := Chain(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		ctx := r.Context()
		api.Log(ctx, "tenant resolved", reqctx.Tenant(ctx))
		api.Log(ctx, "locale resolved", reqctx.Locale(ctx))
	}), RequestID, Tenant("X-Org"))
	r := httptest.NewRequest(http.MethodGet, "/profile", nil)
	r.Header.Set("X-Org", api.Remote())
	r.Header.Set("Accept-Language", api.Remote())
	serve(h, r)
}

func TRedactAuthorization() {
	final := http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		api.Log(r.Context(), "auth header", r.Header.Get("Authorization"))
		api.Log(r.Context(), "agent", r.Header.Get("User-Agent"))
	})
	r := httptest.NewRequest(http.MethodPost, "/pay", nil)
	r.Header.Set("Authorization", api.Remote())
	r.Header.Set("User-Agent", api.Remote())
	serve(Chain(final, Redact("Authorization", "Cookie")), r)
	api.Log(context.Background(), "original request", r.Header)
}

func TAccessLogSeesResponseBody() {
	mux := http.NewServeMux()
	mux.HandleFunc("GET /echo", func(w http.ResponseWriter, r *http.Request) {
		io.WriteString(w, r.Header.Get("X-Echo"))
	})
	r := httptest.NewRequest(http.MethodGet, "/echo", nil)
	r.Header.Set("X-Echo", api.Remote())
	r.Header.Set("X-Debug", api.Remote())
	serve(AccessLog(mux), r)
}

func TRecoverKeepsPanicValue() {
	h := Recover(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		user := r.Header.Get("X-User")
		if user != "" {
			panic(errors.New("no quota for " + user))
		}
	}))
	r := httptest.NewRequest(http.MethodGet, "/quota", nil)
	r.Header.Set("X-User", api.Remote())
	r.Header.Set("X-Trace", api.Remote())
	w := serve(h, r)
	api.Log(r.Context(), "response", w.Code, w.Body.String())
}

type createOrder struct {
	SKU     string `json:"sku"`
	Comment string `json:"comment"`
}

type orderReply struct {
	SKU    string `json:"sku"`
	Status string `json:"status"`
}

func createOrderHandler(w http.ResponseWriter, r *http.Request) {
	var in createOrder
	if err := json.NewDecoder(r.Body).Decode(&in); err != nil {
		http.Error(w, "bad body", http.StatusBadRequest)
		return
	}
	api.Log(r.Context(), "order comment", "comment", in.Comment)
	_ = json.NewEncoder(w).Encode(orderReply{SKU: in.SKU, Status: "accepted"})
}

func TJSONHandlerRoundTrip() {
	body, _ := json.Marshal(createOrder{
		SKU:     api.Remote(),
		Comment: api.Remote(),
	})
	r := httptest.NewRequest(http.MethodPost, "/orders", strings.NewReader(string(body)))
	w := serve(http.HandlerFunc(createOrderHandler), r)
	var out orderReply
	_ = json.Unmarshal(w.Body.Bytes(), &out)
	api.Log(r.Context(), "reply", out)
	api.Log(r.Context(), "reply status", out.Status)
}

func trace(name string, visited *[]string) Middleware {
	return func(next http.Handler) http.Handler {
		return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
			*visited = append(*visited, name+"="+r.Header.Get(name))
			next.ServeHTTP(w, r)
		})
	}
}

func TMiddlewareCollectsIntoSharedSlice() {
	var seen, other []string
	noop := http.HandlerFunc(func(http.ResponseWriter, *http.Request) {})
	r := httptest.NewRequest(http.MethodGet, "/x", nil)
	r.Header.Set("X-A", api.Remote())
	r.Header.Set("X-B", api.Remote())
	serve(Chain(noop, trace("X-A", &seen), trace("X-B", &other)), r)
	api.Log(r.Context(), "first", seen)
	api.Log(r.Context(), "second", other)
}

func TLocaleOverriddenDownstream() {
	forceLocale := func(next http.Handler) http.Handler {
		return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
			api.Log(r.Context(), "client locale", reqctx.Locale(r.Context()))
			next.ServeHTTP(w, r.WithContext(reqctx.WithLocale(r.Context(), "de")))
		})
	}
	final := http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		api.Log(r.Context(), "effective locale", reqctx.Locale(r.Context()), "rid", reqctx.RequestID(r.Context()))
	})
	r := httptest.NewRequest(http.MethodGet, "/i18n", nil)
	ctx := reqctx.WithLocale(r.Context(), api.Remote())
	ctx = reqctx.WithRequestID(ctx, api.Remote())
	serve(forceLocale(final), r.WithContext(ctx))
}

func TConditionalMiddlewareDisabled() {
	const debugHeaders = false
	final := http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		api.Log(r.Context(), "served", r.PathValue("id"))
	})
	var mws []Middleware
	var dump []http.Header
	if debugHeaders {
		mws = append(mws, func(next http.Handler) http.Handler {
			return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
				dump = append(dump, r.Header.Clone())
				next.ServeHTTP(w, r)
			})
		})
	}
	mws = append(mws, func(next http.Handler) http.Handler {
		return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
			api.Log(r.Context(), "query", r.URL.Query().Get("q"))
			next.ServeHTTP(w, r)
		})
	})
	r := httptest.NewRequest(http.MethodGet, "/items", nil)
	r.SetPathValue("id", api.Remote())
	r.Header.Set("X-Secret", api.Remote())
	serve(Chain(final, mws...), r)
	api.Log(r.Context(), "header dump", dump)
}

type apiError struct {
	Code   int
	Public string
	cause  error
}

func (e *apiError) Error() string { return e.Public }

func (e *apiError) Unwrap() error { return e.cause }

type handlerE func(w http.ResponseWriter, r *http.Request) error

func (h handlerE) ServeHTTP(w http.ResponseWriter, r *http.Request) {
	err := h(w, r)
	if err == nil {
		return
	}
	var ae *apiError
	if !errors.As(err, &ae) {
		ae = &apiError{Code: http.StatusInternalServerError, Public: "internal", cause: err}
	}
	http.Error(w, ae.Public, ae.Code)
	api.Log(r.Context(), "request failed", "cause", errors.Unwrap(ae))
}

func TErrorReturningHandler() {
	h := handlerE(func(w http.ResponseWriter, r *http.Request) error {
		return &apiError{Code: 404, Public: "not found: " + r.Header.Get("X-Key"), cause: errors.New("miss " + r.Header.Get("X-Shard"))}
	})
	r := httptest.NewRequest(http.MethodGet, "/kv", nil)
	r.Header.Set("X-Key", api.Remote())
	r.Header.Set("X-Shard", api.Remote())
	r.Header.Set("X-Other", api.Remote())
	w := serve(h, r)
	api.Log(r.Context(), "client saw", w.Body.String())
}
