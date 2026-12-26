package main

import (
	"encoding/json"
	"log/slog"
	"net/http"
	"strconv"

	"github.com/google/uuid"

	ordersv1 "example.com/shop/api/orders/v1"
)

const maxBody = 64 << 10

// Handler serves the HTTP API and calls the orders service.
type Handler struct {
	logger *slog.Logger
	orders ordersv1.OrdersServiceClient
}

// Routes returns the HTTP routes of the gateway.
func (h *Handler) Routes() http.Handler {
	mux := http.NewServeMux()
	mux.HandleFunc("POST /orders", h.createOrder)
	mux.HandleFunc("GET /orders", h.listOrders)
	mux.HandleFunc("GET /orders/{id}", h.getOrder)
	return mux
}

type createBody struct {
	Email        string     `json:"email"`
	Note         string     `json:"note"`
	Items        []bodyItem `json:"items"`
	Street       string     `json:"street"`
	City         string     `json:"city"`
	Zip          string     `json:"zip"`
	Country      string     `json:"country"`
	Instructions string     `json:"instructions"`
	PickupPoint  string     `json:"pickup_point"`
}

type bodyItem struct {
	SKU        string `json:"sku"`
	Quantity   int32  `json:"quantity"`
	PriceCents int64  `json:"price_cents"`
}

func (b createBody) request() *ordersv1.CreateOrderRequest {
	req := &ordersv1.CreateOrderRequest{
		CustomerEmail: b.Email,
		Note:          b.Note,
		Address:       &ordersv1.Address{Street: b.Street, City: b.City, Zip: b.Zip, Country: b.Country},
	}
	for _, item := range b.Items {
		req.Items = append(req.Items, &ordersv1.Item{Sku: item.SKU, Quantity: item.Quantity, PriceCents: item.PriceCents})
	}
	if b.PickupPoint != "" {
		req.Delivery = &ordersv1.CreateOrderRequest_Pickup{Pickup: &ordersv1.PickupDelivery{PointId: b.PickupPoint}}
	} else {
		req.Delivery = &ordersv1.CreateOrderRequest_Courier{Courier: &ordersv1.CourierDelivery{Instructions: b.Instructions}}
	}
	return req
}

func (h *Handler) createOrder(w http.ResponseWriter, r *http.Request) {
	var body createBody
	if err := json.NewDecoder(http.MaxBytesReader(w, r.Body, maxBody)).Decode(&body); err != nil {
		http.Error(w, "the body is not valid JSON", http.StatusBadRequest)
		return
	}
	response, err := h.orders.CreateOrder(r.Context(), body.request())
	if err != nil {
		h.fail(w, r, "create order", err)
		return
	}
	h.reply(w, r, http.StatusCreated, response)
}

func (h *Handler) getOrder(w http.ResponseWriter, r *http.Request) {
	h.logger.InfoContext(r.Context(), "order requested", "client", r.Header.Get("X-Client-Version"))

	id := r.PathValue("id")
	if _, err := uuid.Parse(id); err != nil {
		http.Error(w, "the id is not a UUID", http.StatusBadRequest)
		return
	}
	h.logger.InfoContext(r.Context(), "fetch order", "order_id", id)

	order, err := h.orders.GetOrder(r.Context(), &ordersv1.GetOrderRequest{Id: id})
	if err != nil {
		h.fail(w, r, "get order", err)
		return
	}
	h.reply(w, r, http.StatusOK, order)
}

func (h *Handler) listOrders(w http.ResponseWriter, r *http.Request) {
	query := r.URL.Query()
	number, err := strconv.ParseInt(query.Get("page"), 10, 32)
	if err != nil {
		number = 1
	}
	response, err := h.orders.ListOrders(r.Context(), &ordersv1.ListOrdersRequest{
		Status: query.Get("status"),
		Page:   &ordersv1.Page{Number: int32(number), SortBy: query.Get("sort")},
	})
	if err != nil {
		h.fail(w, r, "list orders", err)
		return
	}
	h.reply(w, r, http.StatusOK, response)
}

func (h *Handler) fail(w http.ResponseWriter, r *http.Request, action string, err error) {
	h.logger.ErrorContext(r.Context(), action, "error", err)
	http.Error(w, action+" failed", http.StatusBadGateway)
}

func (h *Handler) reply(w http.ResponseWriter, r *http.Request, code int, body any) {
	w.Header().Set("Content-Type", "application/json")
	w.WriteHeader(code)
	if err := json.NewEncoder(w).Encode(body); err != nil {
		h.logger.WarnContext(r.Context(), "write response", "error", err)
	}
}
