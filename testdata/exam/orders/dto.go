package orders

import (
	"example.com/exam/orders/domain"
)

type CreateOrderRequest struct {
	ID         string
	CustomerID string
	Name       string
	Phone      string
	Address    string
	Comment    string
}

type OrderResponse struct {
	ID      string
	Status  string
	Address string
	Phone   string
}

func toDomain(r CreateOrderRequest) domain.Order {
	return domain.Order{
		ID:         r.ID,
		CustomerID: r.CustomerID,
		Contact:    domain.Contact{Name: r.Name, Phone: r.Phone},
		Address:    r.Address,
		Comment:    r.Comment,
	}
}

func maskPhone(p string) string {
	if p == "" {
		return ""
	}
	return "+7*******"
}

func toResponse(o domain.Order) OrderResponse {
	return OrderResponse{
		ID:      o.ID,
		Status:  string(o.Status),
		Address: o.Address,
		Phone:   maskPhone(o.Contact.Phone),
	}
}
