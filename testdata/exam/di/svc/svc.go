package svc

import (
	"context"
	"fmt"

	"example.com/exam/di/repo"
)

type Service struct {
	users repo.Users
}

func New(u repo.Users) *Service { return &Service{users: u} }

func (s *Service) Register(ctx context.Context, id, name, email string) (*repo.User, error) {
	u := &repo.User{ID: id, Name: name, Email: email}
	if err := s.users.Save(ctx, u); err != nil {
		return nil, fmt.Errorf("register %s: %w", id, err)
	}
	return u, nil
}

func (s *Service) Email(ctx context.Context, id string) (string, error) {
	u, err := s.users.Get(ctx, id)
	if err != nil {
		return "", fmt.Errorf("email: %w", err)
	}
	return u.Email, nil
}
