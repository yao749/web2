#include <iostream>
#include <vector>
using namespace std;

int main() {
    long long a, b;
    cin >> a >> b;
    // 逐块分配并触写，撑爆 256MB 运行上限
    vector<vector<char>> hog;
    for (int i = 0; i < 1024; ++i) {
        hog.emplace_back(1 << 20, (char)i);   // 每块 1MB，累计 1GB
    }
    cout << a + b << " " << hog.size() << "\n";
    return 0;
}
