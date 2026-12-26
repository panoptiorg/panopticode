// Package dto has the wire shapes of the identity providers.
package dto

import "encoding/xml"

type PersonJSON struct {
	FirstName string            `json:"first_name"`
	LastName  string            `json:"last_name"`
	Document  DocumentJSON      `json:"document"`
	Internal  string            `json:"-"`
	Extra     map[string]string `json:"extra,omitempty"`
}

type DocumentJSON struct {
	Number string `json:"number"`
	Issuer string `json:"issuer,omitempty"`
}

type VerdictXML struct {
	XMLName xml.Name `xml:"verdict"`
	Ref     string   `xml:"ref,attr"`
	Status  string   `xml:"status"`
	Comment string   `xml:"comment"`
	Matches []Match  `xml:"matches>match"`
}

type Match struct {
	List  string `xml:"list,attr"`
	Alias string `xml:",chardata"`
}
