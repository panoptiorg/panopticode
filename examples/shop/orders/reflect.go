package main

import "reflect"

// fieldText returns the text field with the given name, or "" when there is none.
func fieldText(message any, name string) string {
	value := reflect.Indirect(reflect.ValueOf(message))
	if value.Kind() != reflect.Struct {
		return ""
	}
	field := value.FieldByName(name)
	if field.Kind() != reflect.String {
		return ""
	}
	return field.String()
}
