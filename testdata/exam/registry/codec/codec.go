// Package codec is a registry of payload decoders filled by init functions.
package codec

import "strings"

type Record map[string]string

type Decoder func(raw string) Record

var decoders = map[string]Decoder{}

func init() {
	decoders["plain"] = func(raw string) Record { return Record{"body": raw} }
	decoders["upper"] = func(raw string) Record { return Record{"body": strings.ToUpper(raw)} }
	decoders["drop"] = func(string) Record { return Record{"body": "-"} }
}

func Decode(kind, raw string) Record {
	d, ok := decoders[kind]
	if !ok {
		return Record{"error": "unknown kind " + kind}
	}
	return d(raw)
}
