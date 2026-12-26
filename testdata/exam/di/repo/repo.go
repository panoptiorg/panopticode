package repo

import (
	"context"
	"fmt"

	"example.com/exam/api"
)

type User struct {
	ID    string
	Name  string
	Email string
}

type Users interface {
	Get(ctx context.Context, id string) (*User, error)
	Save(ctx context.Context, u *User) error
}

type Memory struct{ data map[string]*User }

func NewMemory() *Memory { return &Memory{data: map[string]*User{}} }

func (m *Memory) Get(_ context.Context, id string) (*User, error) {
	u, ok := m.data[id]
	if !ok {
		return nil, fmt.Errorf("user %s not found", id)
	}
	return u, nil
}

func (m *Memory) Save(_ context.Context, u *User) error {
	m.data[u.ID] = u
	return nil
}

type Logging struct{ Next Users }

func (l Logging) Get(ctx context.Context, id string) (*User, error) {
	api.Log(nil, "get", id)
	u, err := l.Next.Get(ctx, id)
	if err != nil {
		api.Log(nil, "get failed", err)
	}
	return u, err
}

func (l Logging) Save(ctx context.Context, u *User) error {
	api.Log(nil, "save", u.Name)
	return l.Next.Save(ctx, u)
}
