.data
value: .word 0x80000000
.text
la x1, value
lw x2, 0(x1)
lwu x3, 0(x1)
