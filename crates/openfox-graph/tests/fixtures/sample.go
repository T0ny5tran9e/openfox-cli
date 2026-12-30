package main

import (
	"fmt"
	"strings"
)

type Person struct {
	Name string
	Age  int
}

func (p Person) Greet() string {
	return fmt.Sprintf("Hello, %s", p.Name)
}

func NewPerson(name string, age int) Person {
	return Person{Name: name, Age: age}
}
