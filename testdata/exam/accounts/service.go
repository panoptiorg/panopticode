package accounts

import (
	"fmt"

	"example.com/exam/accounts/bank"
	"example.com/exam/accounts/repo"
)

type Service struct {
	accounts *repo.Repo[bank.Account]
	ledger   *bank.Ledger
}

func NewService() *Service {
	return &Service{accounts: repo.New[bank.Account]("account"), ledger: &bank.Ledger{}}
}

func (s *Service) Open(a bank.Account) { s.accounts.Put(a) }

func (s *Service) Transfer(from, to string, amount bank.Money, purpose string) (err error) {
	defer func() {
		if err != nil {
			err = fmt.Errorf("transfer %s -> %s: %w", from, to, err)
		}
	}()
	src, err := s.accounts.Get(from)
	if err != nil {
		return err
	}
	dst, err := s.accounts.Get(to)
	if err != nil {
		return err
	}
	if err := src.Debit(amount); err != nil {
		return err
	}
	dst.Credit(amount)
	s.accounts.Put(src)
	s.accounts.Put(dst)
	s.ledger.Add(bank.Entry{From: from, To: to, Amount: amount, Purpose: purpose})
	return nil
}
