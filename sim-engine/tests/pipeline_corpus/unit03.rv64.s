.data
value: .dword 0x100000007
.text
la x2, value
ld x1, 0(x2)
addi x5, x0, 100
add x3, x1, x1
